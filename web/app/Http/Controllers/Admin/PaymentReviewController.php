<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\AdminAudit;
use App\Auth\FormInput;
use App\Auth\MoneyGate;
use App\Auth\Text;
use App\Core\Admin\Moderation;
use App\Models\User;
use App\Pay\Data\Chains;
use App\Pay\Data\PayReviewItem;
use App\Pay\PayClient;
use App\Support\Internal\ServiceRefusal;
use App\Support\ValkeyHealth;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class PaymentReviewController extends AdminController
{
    public const STATE = 'open|waiting_customer|auto|resolved';

    public const MAX_VALUE_CENTS = 100_000_000;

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
        $current = $state ?? 'open';
        $page = $this->pay->reviews($this->actor($request), $current, $cursor);
        $next = null;
        if ($page->next !== null) {
            $next = $state === null
                ? route('admin.payments.review.after', ['cursor' => $page->next])
                : route('admin.payments.review.status.after', ['state' => $state, 'cursor' => $page->next]);
        }

        return $this->page('admin.payments.review', ['items' => $page->items, 'state' => $current, 'next' => $next], $request);
    }

    public function show(Request $request, string $uuid): View
    {
        $item = $this->pay->review($this->actor($request), $uuid);
        $ids = [$item->resolvedBy, $item->order?->userId, $item->starsPayment?->userId];
        foreach ($item->suggestions as $suggestion) {
            $ids[] = $suggestion->userId;
        }

        return $this->page('admin.payments.review-item', ['item' => $item, 'usernames' => self::usernames($ids)], $request);
    }

    public function resolve(Request $request, string $uuid): RedirectResponse
    {
        $back = static fn (array $errors): RedirectResponse => redirect()->route('admin.payments.review.show', ['uuid' => $uuid], 303)
            ->withInput($request->only(['action', 'order_ref', 'username', 'value_usd', 'refund_network', 'refund_asset', 'refund_amount', 'refund_txid']))
            ->withErrors($errors);
        $reason = FormInput::confirmed($request) ? $this->reason($request) : null;
        if ($reason === null) {
            return $back(['action' => Text::get('admin.errors.reason_and_confirm')]);
        }
        $actor = $this->actor($request);
        $item = $this->pay->review($actor, $uuid);
        $action = FormInput::choice($request, 'action', PayReviewItem::ACTIONS);
        if (! $item->isLive() || $action === null || ! in_array($action, $item->allowed, true)) {
            return $back(['action' => Text::get('validation.codes.not_allowed')]);
        }
        [$body, $errors] = self::resolution($request, $item, $action);
        if ($body === null) {
            return $back($errors);
        }
        $refused = $this->gate->refuse($request);
        if ($refused !== null) {
            return $back($refused);
        }
        try {
            $resolved = $this->pay->resolve($actor, $uuid, $body + ['reason' => $reason]);
        } catch (ServiceRefusal $refusal) {
            return $back(['action' => Text::get('validation.codes.'.PaymentOrdersController::adminCode($refusal))]);
        }
        $details = ['kind' => $item->kind, 'resolution' => $action, 'reason' => $reason];
        if ($body['order_ref'] !== null) {
            $details['order_ref'] = $body['order_ref'];
        }
        if ($body['user_id'] !== null) {
            $details['user_id'] = $body['user_id'];
        }
        if ($body['value_cents'] !== null) {
            $details['value_cents'] = $body['value_cents'];
        }
        if ($body['refund'] !== null) {
            $details['refund_txid'] = $body['refund']['txid'];
        }
        $this->record($request, 'pay.review.resolve', 'review', $resolved->id, $details);

        return $this->done($request, 'admin.payments.review.show', ['uuid' => $uuid], Text::get('admin.payments.review.resolved'));
    }

    /** @return array{0: array{action: string, order_ref: string|null, user_id: string|null, value_cents: int|null, refund: array{network: string, asset: string, amount: string, txid: string}|null}|null, 1: array<string, string>} */
    public static function resolution(Request $request, PayReviewItem $item, string $action): array
    {
        $orderRef = null;
        $userId = null;
        $value = null;
        $refund = null;
        if ($action === 'credit_order') {
            $raw = FormInput::string($request, 'order_ref', 32) ?? '';
            $orderRef = mb_strtolower(str_replace('-', '', trim($raw)));
            if (preg_match(Chains::REF, $orderRef) !== 1) {
                return [null, ['order_ref' => Text::get('validation.codes.invalid', ['field' => Text::get('admin.payments.columns.order')])]];
            }
        }
        if ($action === 'to_credit') {
            $username = mb_strtolower(trim(FormInput::string($request, 'username', 64) ?? ''));
            $user = preg_match('/\A[a-z0-9_]{3,24}\z/', $username) === 1 ? User::query()->where('username', $username)->first() : null;
            if (! $user instanceof User) {
                return [null, ['username' => Text::get('validation.codes.invalid', ['field' => Text::get('admin.payments.columns.user')])]];
            }
            $userId = $user->id;
            if ($item->kind === 'unattributed') {
                $value = self::cents(FormInput::string($request, 'value_usd', 16) ?? '');
                if ($value === null) {
                    return [null, ['value_usd' => Text::get('validation.codes.invalid', ['field' => Text::get('admin.payments.review.value')])]];
                }
            }
        }
        if ($action === 'refunded') {
            [$refund, $errors] = PaymentOrdersController::refundInput($request, 'refund_');
            if ($refund === null) {
                return [null, $errors !== [] ? $errors : ['refund_txid' => Text::get('validation.codes.required', ['field' => Text::get('admin.payments.refund.txid')])]];
            }
        }

        return [['action' => $action, 'order_ref' => $orderRef, 'user_id' => $userId, 'value_cents' => $value, 'refund' => $refund], []];
    }

    public static function cents(string $usd): ?int
    {
        if (preg_match('/\A(0|[1-9][0-9]{0,5})(?:\.([0-9]{2}))?\z/', trim($usd), $match) !== 1) {
            return null;
        }
        $cents = (int) $match[1] * 100 + (int) ($match[2] ?? '0');

        return $cents >= 1 && $cents <= self::MAX_VALUE_CENTS ? $cents : null;
    }
}
