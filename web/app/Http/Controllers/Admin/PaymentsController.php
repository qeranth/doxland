<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\AdminAudit;
use App\Auth\FormInput;
use App\Auth\MoneyGate;
use App\Auth\Text;
use App\Core\Admin\Moderation;
use App\Pay\Data\Chains;
use App\Pay\PayClient;
use App\Support\Internal\ServiceRefusal;
use App\Support\ValkeyHealth;
use App\Telegram\TgClient;
use App\Telegram\TgUnavailable;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class PaymentsController extends AdminController
{
    public const NETWORK = 'bitcoin|litecoin|ethereum|bsc|polygon|arbitrum|base|tron|solana|ton';

    public function __construct(
        Moderation $moderation,
        AdminAudit $audit,
        Cache $cache,
        ValkeyHealth $valkey,
        private readonly PayClient $pay,
        private readonly TgClient $telegram,
        private readonly MoneyGate $gate,
    ) {
        parent::__construct($moderation, $audit, $cache, $valkey);
    }

    public function overview(Request $request): View
    {
        return $this->page('admin.payments.overview', ['overview' => $this->pay->overview($this->actor($request))], $request);
    }

    public function health(Request $request): View
    {
        $actor = $this->actor($request);
        try {
            $bot = $this->telegram->status($actor);
        } catch (TgUnavailable) {
            $bot = null;
        }

        return $this->page('admin.payments.health', ['health' => $this->pay->health($actor), 'bot' => $bot], $request);
    }

    public function networks(Request $request): View
    {
        return $this->page('admin.payments.networks', ['networks' => $this->pay->networks($this->actor($request))], $request);
    }

    public function ledger(Request $request, ?string $cursor = null): View
    {
        $page = $this->pay->ledger($this->actor($request), $cursor);

        return $this->page('admin.payments.ledger', [
            'items' => $page->items,
            'next' => $page->next === null ? null : route('admin.payments.ledger.after', ['cursor' => $page->next]),
        ], $request);
    }

    public function verify(Request $request): RedirectResponse
    {
        $result = $this->pay->verifyInvariants($this->actor($request));
        $this->record($request, 'pay.invariants.verify', 'invariants', 'pay', ['ok' => $result['ok'], 'violations' => $result['violations']]);
        $request->session()->flash('notice', [
            'type' => $result['ok'] ? 'ok' : 'error',
            'text' => $result['ok']
                ? Text::get('admin.payments.invariants.verified')
                : trans_choice('admin.payments.invariants.failed', $result['violations'], ['count' => $result['violations']]),
        ]);

        return redirect()->route('admin.payments.health', [], 303);
    }

    public function rescan(Request $request, string $network): RedirectResponse
    {
        $back = static fn (array $errors): RedirectResponse => redirect()->route('admin.payments.networks', [], 303)
            ->withInput(['network' => $network])
            ->withErrors($errors);
        $reason = FormInput::confirmed($request) ? $this->reason($request) : null;
        if ($reason === null) {
            return $back(['action' => Text::get('admin.errors.reason_and_confirm')]);
        }
        $from = FormInput::string($request, 'from', 32);
        if ($from === null || preg_match('/\A[1-9][0-9]{0,15}\z/', $from) !== 1 || (int) $from > PayClient::MAX_JSON_INTEGER || ! in_array($network, Chains::NETWORKS, true)) {
            return $back(['from' => Text::get('validation.codes.invalid', ['field' => Text::get('admin.payments.rescan.from')])]);
        }
        $refused = $this->gate->refuse($request);
        if ($refused !== null) {
            return $back($refused);
        }
        try {
            $this->pay->rescan($this->actor($request), $network, (int) $from, $reason);
        } catch (ServiceRefusal $refusal) {
            return $back(['from' => Text::get('validation.codes.'.($refusal->is('too_far') ? 'too_far' : 'invalid'), ['field' => Text::get('admin.payments.rescan.from')])]);
        }
        $this->record($request, 'pay.watcher.rescan', 'watcher', $network, ['from' => $from, 'reason' => $reason]);

        return $this->done($request, 'admin.payments.networks', [], Text::get('admin.payments.rescan.done'));
    }
}
