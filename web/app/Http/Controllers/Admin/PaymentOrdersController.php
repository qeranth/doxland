<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\AdminAudit;
use App\Auth\FormInput;
use App\Auth\MoneyGate;
use App\Auth\Text;
use App\Core\Admin\Moderation;
use App\Pay\Data\Chains;
use App\Pay\Data\PayOrderSummary;
use App\Pay\PayClient;
use App\Support\Internal\ServiceRefusal;
use App\Support\ValkeyHealth;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class PaymentOrdersController extends AdminController
{
    public const STATE = 'open|underpaid|review|fulfilled|expired|cancelled|credited|refunded|reversed';

    public const REF = '[0-9a-hjkmnp-tv-z]{16}';

    public function __construct(
        Moderation $moderation,
        AdminAudit $audit,
        Cache $cache,
        ValkeyHealth $valkey,
        private readonly PayClient $pay,
        private readonly MoneyGate $gate,
    ) {
        parent::__construct($moderation, $audit, $cache, $valkey);
    }

    public function allAfter(Request $request, string $cursor): View
    {
        return $this->index($request, null, $cursor);
    }

    public function index(Request $request, ?string $state = null, ?string $cursor = null): View
    {
        $page = $this->pay->adminOrders($this->actor($request), $state, $cursor);
        $next = null;
        if ($page->next !== null) {
            $next = $state === null
                ? route('admin.payments.orders.after', ['cursor' => $page->next])
                : route('admin.payments.orders.status.after', ['state' => $state, 'cursor' => $page->next]);
        }

        return $this->page('admin.payments.orders', [
            'items' => $page->items,
            'state' => $state,
            'next' => $next,
            'usernames' => self::usernames(array_map(static fn (PayOrderSummary $order): ?string => $order->userId, $page->items)),
        ], $request);
    }

    public function show(Request $request, string $ref): View
    {
        $detail = $this->pay->adminOrder($this->actor($request), $ref);
        $order = $detail['order'];
        $ids = [$order->userId];
        foreach ($order->reviewItems as $item) {
            $ids[] = $item->resolvedBy;
        }

        return $this->page('admin.payments.order', [
            'order' => $order,
            'forms' => ['refund' => $detail['refundAllowed']],
            'usernames' => self::usernames($ids),
        ], $request);
    }

    public function refund(Request $request, string $ref): RedirectResponse
    {
        $back = static fn (array $errors): RedirectResponse => redirect()->route('admin.payments.orders.show', ['ref' => $ref], 303)
            ->withInput($request->only(['network', 'asset', 'amount', 'txid']))
            ->withErrors($errors);
        $reason = FormInput::confirmed($request) ? $this->reason($request) : null;
        if ($reason === null) {
            return $back(['action' => Text::get('admin.errors.reason_and_confirm')]);
        }
        [$refund, $errors] = self::refundInput($request, '');
        if ($refund === null) {
            return $back($errors !== [] ? $errors : ['network' => Text::get('validation.codes.required', ['field' => Text::get('admin.payments.columns.network')])]);
        }
        $refused = $this->gate->refuse($request);
        if ($refused !== null) {
            return $back($refused);
        }
        try {
            $order = $this->pay->refundOrder($this->actor($request), $ref, $refund + ['reason' => $reason]);
        } catch (ServiceRefusal $refusal) {
            $field = $refusal->is('duplicate') ? 'txid' : 'action';

            return $back([$field => Text::get('validation.codes.'.self::adminCode($refusal), ['field' => Text::get('admin.payments.refund.txid')])]);
        }
        $this->record($request, 'pay.order.refund', 'order', $order->ref, [
            'network' => $refund['network'],
            'asset' => $refund['asset'],
            'amount' => $refund['amount'],
            'txid' => $refund['txid'],
            'reason' => $reason,
        ]);

        return $this->done($request, 'admin.payments.orders.show', ['ref' => $order->ref], Text::get('admin.payments.refund.recorded'));
    }

    /** @return array{0: array{network: string, asset: string, amount: string, txid: string}|null, 1: array<string, string>} */
    public static function refundInput(Request $request, string $prefix): array
    {
        $network = FormInput::choice($request, $prefix.'network', Chains::NETWORKS);
        $asset = FormInput::choice($request, $prefix.'asset', Chains::ASSETS);
        $blank = static fn (string $field): bool => in_array($request->input($prefix.$field), [null, ''], true);
        if ($blank('network') && $blank('asset') && $blank('amount') && $blank('txid')) {
            return [null, []];
        }
        if ($network === null) {
            return [null, [$prefix.'network' => Text::get('validation.codes.required', ['field' => Text::get('admin.payments.columns.network')])]];
        }
        $decimals = $asset === null ? null : Chains::decimals($network, $asset);
        if ($asset === null || $decimals === null) {
            return [null, [$prefix.'asset' => Text::get('validation.codes.asset_unavailable')]];
        }
        $amount = Chains::atomic(FormInput::string($request, $prefix.'amount', 100) ?? '', $decimals);
        if ($amount === null) {
            return [null, [$prefix.'amount' => Text::get('validation.codes.invalid', ['field' => Text::get('admin.payments.refund.amount')])]];
        }
        $txid = Chains::normaliseTxid($network, FormInput::string($request, $prefix.'txid', 256) ?? '');
        if ($txid === null) {
            return [null, [$prefix.'txid' => Text::get('validation.codes.invalid', ['field' => Text::get('admin.payments.refund.txid')])]];
        }

        return [['network' => $network, 'asset' => $asset, 'amount' => $amount, 'txid' => $txid], []];
    }

    public static function adminCode(ServiceRefusal $refusal): string
    {
        return match (true) {
            $refusal->is('validation_failed') => 'invalid',
            in_array($refusal->error, PayClient::ADMIN_CODES, true) => $refusal->error,
            default => 'invalid',
        };
    }
}
