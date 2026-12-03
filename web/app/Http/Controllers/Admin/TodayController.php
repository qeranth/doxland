<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\AdminAudit;
use App\Auth\FormInput;
use App\Auth\Text;
use App\Core\Admin\Moderation;
use App\Core\CoreFailure;
use App\Core\Data\Pick;
use App\Core\DiscoveryApi;
use App\Support\Metrics;
use App\Support\Refusals;
use App\Support\ValkeyHealth;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class TodayController extends AdminController
{
    public function __construct(
        Moderation $moderation,
        AdminAudit $audit,
        Cache $cache,
        ValkeyHealth $valkey,
        private readonly DiscoveryApi $discovery,
        private readonly Metrics $metrics,
    ) {
        parent::__construct($moderation, $audit, $cache, $valkey);
    }

    public function show(Request $request): View
    {
        $today = $this->discovery->modToday($this->actor($request));

        return $this->page('admin.today', [
            'day' => $today['day'],
            'pick' => $today['pick'],
            'candidates' => $today['candidates'],
            'audit' => [],
        ], $request);
    }

    public function veto(Request $request): RedirectResponse
    {
        $reason = $this->reason($request);
        if ($reason === null || ! FormInput::confirmed($request)) {
            return $this->fail('admin.today', [], Text::get('admin.errors.reason_and_confirm'));
        }
        $response = $this->discovery->veto($this->actor($request), $reason);
        if (! $response->ok()) {
            $this->metrics->increment('doxland_web_discover_total', ['action' => 'veto', 'result' => 'refused']);
            if ($response->status === 409) {
                return $this->fail('admin.today', [], Text::get('admin.today.closed'));
            }
            if (! Refusals::refusable($response)) {
                throw CoreFailure::from($response);
            }

            return $this->fail('admin.today', [], Refusals::message($response));
        }
        $this->metrics->increment('doxland_web_discover_total', ['action' => 'veto', 'result' => 'done']);
        $this->discovery->forgetToday();
        $pick = $response->json['pick'] ?? null;
        $day = is_array($pick) && is_string($pick['day'] ?? null) && preg_match(Pick::DAY, $pick['day']) === 1 ? $pick['day'] : gmdate('Y-m-d');
        $this->record($request, 'today.veto', 'today', $day, ['reason' => $reason]);

        return $this->done($request, 'admin.today', [], Text::forCode('admin.actions.done.today.', 'veto', 'community.settings.saved'));
    }
}
