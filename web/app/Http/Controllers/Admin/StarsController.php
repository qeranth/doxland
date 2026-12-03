<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\AdminAudit;
use App\Auth\FormInput;
use App\Auth\MoneyGate;
use App\Auth\Text;
use App\Core\Admin\Moderation;
use App\Pay\Data\PayStarsPayment;
use App\Pay\PayClient;
use App\Support\Internal\ServiceRefusal;
use App\Support\ValkeyHealth;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class StarsController extends AdminController
{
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

    public function index(Request $request, ?string $cursor = null): View
    {
        $page = $this->pay->starsPayments($this->actor($request), $cursor);

        return $this->page('admin.payments.stars', [
            'items' => $page->items,
            'next' => $page->next === null ? null : route('admin.payments.stars.after', ['cursor' => $page->next]),
            'usernames' => self::usernames(array_map(static fn (PayStarsPayment $payment): string => $payment->userId, $page->items)),
        ], $request);
    }

    public function show(Request $request, string $uuid): View
    {
        $detail = $this->pay->starsPayment($this->actor($request), $uuid);
        $payment = $detail['payment'];

        return $this->page('admin.payments.stars-payment', [
            'payment' => $payment,
            'forms' => ['refund' => $detail['refundAllowed']],
            'usernames' => self::usernames([$payment->userId, $payment->refund?->requestedBy]),
        ], $request);
    }

    public function refund(Request $request, string $uuid): RedirectResponse
    {
        $reason = FormInput::confirmed($request) ? $this->reason($request) : null;
        if ($reason === null) {
            return $this->fail('admin.payments.stars.show', ['uuid' => $uuid], Text::get('admin.errors.reason_and_confirm'));
        }
        $refused = $this->gate->refuse($request);
        if ($refused !== null) {
            return redirect()->route('admin.payments.stars.show', ['uuid' => $uuid], 303)->withErrors($refused);
        }
        try {
            $payment = $this->pay->refundStars($this->actor($request), $uuid, $reason);
        } catch (ServiceRefusal $refusal) {
            return $this->fail('admin.payments.stars.show', ['uuid' => $uuid], Text::get('validation.codes.'.PaymentOrdersController::adminCode($refusal)));
        }
        $this->record($request, 'pay.stars.refund', 'stars_payment', $payment->id, [
            'charge_id' => $payment->chargeId,
            'order_ref' => $payment->orderRef,
            'stars' => $payment->stars,
            'reason' => $reason,
        ]);

        return $this->done($request, 'admin.payments.stars.show', ['uuid' => $uuid], Text::get('admin.payments.refund.requested'));
    }
}
