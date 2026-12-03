<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\AdminAudit;
use App\Auth\Text;
use App\Core\Admin\Moderation;
use App\Pay\PayClient;
use App\Pay\PayUnavailable;
use App\Support\ValkeyHealth;
use App\Telegram\TgClient;
use App\Telegram\TgUnavailable;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class AuditController extends AdminController
{
    public const RESULT_FLASH = 'doxland.audit_result';

    public function __construct(
        Moderation $moderation,
        AdminAudit $audit,
        Cache $cache,
        ValkeyHealth $valkey,
        private readonly PayClient $pay,
        private readonly TgClient $telegram,
    ) {
        parent::__construct($moderation, $audit, $cache, $valkey);
    }

    public function index(Request $request, ?string $seq = null): View
    {
        $page = $this->audit->page($seq === null ? null : (int) $seq);
        $result = $request->session()->get(self::RESULT_FLASH);

        return $this->page('admin.audit.web', [
            'entries' => $page['items'],
            'next' => $page['next_before'] === null ? null : route('admin.audit.before', ['seq' => $page['next_before']]),
            'result' => is_array($result) ? $result : null,
        ], $request);
    }

    public function core(Request $request, ?string $seq = null): View
    {
        $page = $this->moderation->audit($this->actor($request), $seq === null ? null : (int) $seq);

        return $this->page('admin.audit.core', [
            'entries' => $page['items'],
            'next' => $page['next_before'] === null ? null : route('admin.audit.core.before', ['seq' => $page['next_before']]),
        ], $request);
    }

    public function pay(Request $request, ?string $seq = null): View
    {
        $page = $this->pay->audit($this->actor($request), $seq === null ? null : (int) $seq);
        $result = $request->session()->get(self::RESULT_FLASH);

        return $this->page('admin.audit.pay', [
            'entries' => $page['items'],
            'next' => $page['next_before'] === null ? null : route('admin.audit.pay.before', ['seq' => $page['next_before']]),
            'result' => is_array($result) ? $result : null,
        ], $request);
    }

    public function tg(Request $request, ?string $seq = null): View
    {
        $page = $this->telegram->audit($this->actor($request), $seq === null ? null : (int) $seq);
        $result = $request->session()->get(self::RESULT_FLASH);

        return $this->page('admin.audit.tg', [
            'entries' => $page['items'],
            'next' => $page['next_before'] === null ? null : route('admin.audit.tg.before', ['seq' => $page['next_before']]),
            'result' => is_array($result) ? $result : null,
        ], $request);
    }

    public function verify(Request $request): RedirectResponse
    {
        $actor = $this->actor($request);
        $web = $this->audit->verify();
        $chains = [
            'web' => ['ok' => $web->ok, 'checked' => $web->checked, 'first_bad_seq' => $web->firstBadSeq],
            'core' => $this->moderation->verifyAudit($actor),
        ];
        try {
            $chains['pay'] = $this->pay->verifyAudit($actor);
        } catch (PayUnavailable) {
            $chains['pay'] = ['ok' => false, 'checked' => 0, 'first_bad_seq' => null];
        }
        try {
            $chains['tg'] = $this->telegram->verifyAudit($actor);
        } catch (TgUnavailable) {
            $chains['tg'] = ['ok' => false, 'checked' => 0, 'first_bad_seq' => null];
        }
        $details = [];
        $result = [];
        $ok = true;
        foreach ($chains as $chain => $outcome) {
            $details[$chain.'_ok'] = $outcome['ok'];
            $details[$chain.'_checked'] = $outcome['checked'];
            $result[$chain.'_ok'] = $outcome['ok'];
            $result[$chain.'_checked'] = $outcome['checked'];
            $result[$chain.'_bad'] = $outcome['first_bad_seq'];
            $ok = $ok && $outcome['ok'];
        }
        $this->record($request, 'audit.verify', 'audit', 'chains', $details);
        $request->session()->flash(self::RESULT_FLASH, $result);
        $request->session()->flash('notice', [
            'type' => $ok ? 'ok' : 'error',
            'text' => Text::get($ok ? 'admin.audit.verify_ok' : 'admin.audit.verify_failed'),
        ]);

        return redirect()->route('admin.audit', [], 303);
    }
}
