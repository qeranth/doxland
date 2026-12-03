<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CoreFailure;
use App\Core\DiscoveryApi;
use App\Http\Controllers\Controller;
use App\Support\Metrics;
use Carbon\CarbonImmutable;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class TodayController extends Controller
{
    public function __construct(
        private readonly DiscoveryApi $discovery,
        private readonly Metrics $metrics,
    ) {}

    public function show(Request $request, ?string $date = null): Response
    {
        $today = CarbonImmutable::now('UTC')->format('Y-m-d');
        if ($date !== null && strcmp(DiscoveryApi::day($date), $today) > 0) {
            throw CoreFailure::notFound();
        }
        $isToday = $date === null || $date === $today;
        $pick = $this->discovery->today(Actor::fromRequest($request), $isToday ? null : $date);
        if ($pick !== null && $isToday && $pick->day !== $today) {
            $pick = null;
        }
        $this->metrics->increment('doxland_web_discover_total', ['action' => 'today', 'result' => $pick === null ? 'none' : $pick->state]);

        return response()->view('today.show', [
            'pick' => $pick,
            'day' => $isToday ? $today : (string) $date,
            'isToday' => $isToday,
        ]);
    }

    public function days(Request $request, ?string $cursor = null): Response
    {
        $page = $this->discovery->days(Actor::fromRequest($request), $cursor);

        return response()->view('today.days', [
            'picks' => $page->items,
            'next' => $page->next === null ? null : route('days.after', ['cursor' => $page->next]),
            'isFirst' => $cursor === null,
        ]);
    }
}
