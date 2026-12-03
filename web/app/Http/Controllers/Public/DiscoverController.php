<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Auth\ClientIp;
use App\Core\Actor;
use App\Core\SocialApi;
use App\Http\Controllers\Controller;
use App\Support\Http\JsonErrors;
use App\Support\Metrics;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\RateLimiter;

final class DiscoverController extends Controller
{
    public const RECENT_ITEMS = 10;

    public const RECENT_PER_MINUTE = 60;

    public const PEEK_PER_MINUTE = 120;

    public function __construct(
        private readonly SocialApi $social,
        private readonly Metrics $metrics,
    ) {}

    public function next(Request $request, string $id): RedirectResponse|JsonResponse
    {
        $target = $this->social->next(Actor::fromRequest($request), $id);
        if ($target === $id) {
            $target = null;
        }
        $this->metrics->increment('doxland_web_discover_total', ['action' => 'next', 'result' => $target === null ? 'none' : 'found']);
        if ($request->expectsJson()) {
            return response()->json(['next' => $target === null ? null : route('paste.show', ['id' => $target], false)], 200, ['Cache-Control' => 'no-store, private']);
        }

        return self::go($target);
    }

    public function random(Request $request): RedirectResponse
    {
        $target = $this->social->random(Actor::fromRequest($request));
        $this->metrics->increment('doxland_web_discover_total', ['action' => 'random', 'result' => $target === null ? 'none' : 'found']);

        return self::go($target);
    }

    private static function go(?string $target): RedirectResponse
    {
        $redirect = $target === null
            ? redirect()->route('browse', [], 303)
            : redirect()->route('paste.show', ['id' => $target], 303);
        $redirect->headers->set('Cache-Control', 'no-store, private');

        return $redirect;
    }

    public function recent(Request $request): JsonResponse
    {
        $limited = $this->limited($request, 'j-recent', self::RECENT_PER_MINUTE);
        if ($limited !== null) {
            return $limited;
        }
        $items = [];
        foreach ($this->social->recent(Actor::fromRequest($request), null, self::RECENT_ITEMS)->items as $paste) {
            $items[] = [
                'id' => $paste->id,
                'title' => $paste->title,
                'author' => $paste->ownerName,
                'rank' => $paste->ownerRank,
                'at' => $paste->createdAt->utc()->format('Y-m-d\TH:i:s\Z'),
                'lines' => $paste->lineCount,
            ];
        }

        return response()->json(['items' => array_slice($items, 0, self::RECENT_ITEMS)]);
    }

    public function peek(Request $request, string $id): JsonResponse
    {
        $limited = $this->limited($request, 'j-peek', self::PEEK_PER_MINUTE);
        if ($limited !== null) {
            return $limited;
        }
        $peek = $this->social->peek(Actor::fromRequest($request), $id);

        return $peek === null
            ? JsonErrors::code(404, 'not_found')
            : response()->json($peek->toJson());
    }

    private function limited(Request $request, string $bucket, int $perMinute): ?JsonResponse
    {
        $key = $bucket.':'.ClientIp::hash($request);
        if (RateLimiter::hit($key, 60) <= $perMinute) {
            return null;
        }
        $this->metrics->increment('doxland_web_discover_total', ['action' => $bucket === 'j-peek' ? 'peek' : 'recent', 'result' => 'limited']);

        return JsonErrors::code(429, 'rate_limited', max(1, RateLimiter::availableIn($key)));
    }
}
