<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CoreFailure;
use App\Core\Data\BestWeek;
use App\Core\Data\SocialCodes;
use App\Core\Profiles;
use App\Core\SocialApi;
use App\Http\Controllers\Controller;
use Carbon\CarbonImmutable;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class BrowseController extends Controller
{
    public function __construct(
        private readonly SocialApi $social,
        private readonly Profiles $profiles,
    ) {}

    public function index(Request $request, ?string $cursor = null): Response
    {
        $page = $this->social->recent(Actor::fromRequest($request), $cursor);

        return response()->view('browse.index', [
            'pastes' => $page->items,
            'next' => $page->next === null ? null : route('browse.after', ['cursor' => $page->next]),
        ]);
    }

    public function best(Request $request, ?string $week = null): Response
    {
        if ($week !== null && ! self::pastOrCurrentWeek($week)) {
            throw CoreFailure::notFound();
        }
        $best = $this->social->best(Actor::fromRequest($request), $week);
        if (! $best instanceof BestWeek || ($week !== null && $best->week !== $week)) {
            throw CoreFailure::notFound();
        }

        return response()->view('community.best', ['best' => $best, 'week' => $best->week]);
    }

    public function following(Request $request, ?string $cursor = null): Response
    {
        $actor = Actor::fromRequest($request);
        $page = $this->social->following($actor, $cursor);

        return response()->view('community.following', [
            'pastes' => $page->items,
            'next' => $page->next === null ? null : route('following.after', ['cursor' => $page->next]),
            'followingCount' => $this->followingCount($actor),
        ]);
    }

    private function followingCount(Actor $actor): int
    {
        $me = (string) $actor->userId;
        $stats = SocialApi::profileExtras($this->profiles->response($actor, $me), $me)['stats'];
        if ($stats !== null && $stats->following !== null) {
            return $stats->following;
        }

        return count($this->social->people($actor, $me, 'following', null)->items);
    }

    public static function pastOrCurrentWeek(string $week): bool
    {
        if (preg_match(SocialCodes::WEEK, $week, $match) !== 1) {
            return false;
        }
        $start = CarbonImmutable::now('UTC')->setISODate((int) $match[1], (int) $match[2])->startOfDay();
        if ($start->isoWeekYear() !== (int) $match[1] || $start->isoWeek() !== (int) $match[2]) {
            return false;
        }

        return $start->lessThanOrEqualTo(CarbonImmutable::now('UTC'));
    }

    public static function currentWeek(): string
    {
        return self::weekOf(CarbonImmutable::now('UTC'));
    }

    public static function previousWeek(): string
    {
        return self::weekOf(CarbonImmutable::now('UTC')->subWeek());
    }

    public static function weekOf(CarbonImmutable $time): string
    {
        return sprintf('%04d-w%02d', $time->isoWeekYear(), $time->isoWeek());
    }
}
