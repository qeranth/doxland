<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Auth\ClientIp;
use App\Core\Actor;
use App\Core\Data\LiveEvent;
use App\Core\DiscoveryApi;
use App\Http\Controllers\Controller;
use App\Support\Http\JsonErrors;
use App\Support\Metrics;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Illuminate\Support\Facades\RateLimiter;

final class LiveController extends Controller
{
    public const POLL_PER_MINUTE = 60;

    public const SEQ = '/\A(?:0|[1-9][0-9]{0,17})\z/';

    public function __construct(
        private readonly DiscoveryApi $discovery,
        private readonly Metrics $metrics,
    ) {}

    public function index(Request $request, ?string $cursor = null): Response
    {
        $live = $this->discovery->live(Actor::fromRequest($request), $cursor);
        $this->metrics->increment('doxland_web_discover_total', ['action' => 'live', 'result' => 'shown']);

        return response()->view('live.index', [
            'events' => $live['items'],
            'seq' => $live['seq'],
            'next' => $live['next'] === null ? null : route('live.after', ['cursor' => $live['next']]),
            'isFirst' => $cursor === null,
        ]);
    }

    public function after(Request $request, string $seq): JsonResponse
    {
        if (preg_match(self::SEQ, $seq) !== 1) {
            return JsonErrors::code(404, 'not_found');
        }
        $key = 'j-live:'.ClientIp::hash($request);
        if (RateLimiter::hit($key, 60) > self::POLL_PER_MINUTE) {
            $this->metrics->increment('doxland_web_discover_total', ['action' => 'live_poll', 'result' => 'limited']);

            return JsonErrors::code(429, 'rate_limited', max(1, RateLimiter::availableIn($key)));
        }
        $live = $this->discovery->liveAfter(Actor::fromRequest($request), (int) $seq);
        $this->metrics->increment('doxland_web_discover_total', ['action' => 'live_poll', 'result' => $live['items'] === [] ? 'empty' : 'events']);

        return response()->json([
            'items' => array_map(static fn (LiveEvent $event): array => $event->toJson(), $live['items']),
            'seq' => max((int) $seq, $live['seq']),
        ], 200, ['Cache-Control' => 'no-store, private']);
    }
}
