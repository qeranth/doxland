<?php

declare(strict_types=1);

namespace App\Http\Controllers\Admin;

use App\Auth\AdminAudit;
use App\Auth\FormInput;
use App\Auth\Text;
use App\Core\Admin\Moderation;
use App\Core\CoreFailure;
use App\Core\CoreResponse;
use App\Core\Data\ContestSummary;
use App\Core\Data\Json;
use App\Core\Data\SocialCodes;
use App\Core\SocialApi;
use App\Http\Controllers\Public\BrowseController;
use App\Support\Refusals;
use App\Support\ValkeyHealth;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\View\View;

final class ContestController extends AdminController
{
    public const WEEKS_AHEAD = 4;

    public const MAX_VOTES = 100;

    public function __construct(
        Moderation $moderation,
        AdminAudit $audit,
        Cache $cache,
        ValkeyHealth $valkey,
        private readonly SocialApi $social,
    ) {
        parent::__construct($moderation, $audit, $cache, $valkey);
    }

    public function index(Request $request): View
    {
        $actor = $this->actor($request);
        $weeks = [];
        $now = CarbonImmutable::now('UTC');
        for ($ahead = 0; $ahead <= self::WEEKS_AHEAD; $ahead++) {
            $contest = $this->social->contest($actor, BrowseController::weekOf($now->addWeeks($ahead)), null);
            if ($contest !== null) {
                $weeks[] = new ContestSummary($contest->week, $contest->theme, $contest->state, $contest->accepted, null);
            }
        }
        foreach ($this->social->contests($actor, null)->items as $summary) {
            if ($summary->week !== BrowseController::currentWeek()) {
                $weeks[] = $summary;
            }
        }

        return $this->page('admin.contests.index', [
            'weeks' => $weeks,
            'themes' => SocialCodes::CONTEST_THEMES,
        ], $request);
    }

    public function week(Request $request, string $week): View
    {
        $detail = $this->social->modContest($this->actor($request), $week);
        if ($detail === null || $detail->contest->week !== $week) {
            throw CoreFailure::notFound();
        }

        return $this->page('admin.contests.week', [
            'contest' => $detail->contest,
            'entries' => $detail->entries,
            'held' => $detail->held,
        ], $request);
    }

    public function theme(Request $request, string $week): RedirectResponse
    {
        $theme = FormInput::choice($request, 'theme', SocialCodes::CONTEST_THEMES);
        $reason = $this->reason($request);
        if ($theme === null || $reason === null) {
            return $this->fail('admin.contests', [], Text::get('admin.errors.reason_and_confirm'));
        }
        $response = $this->social->setTheme($this->actor($request), $week, $theme, $reason);
        if (! $response->ok()) {
            return $this->refused($response, 'admin.contests', []);
        }
        $this->record($request, 'contest.theme', 'contest', $week, ['theme' => $theme, 'reason' => $reason]);

        return $this->done($request, 'admin.contests', [], Text::get('admin.contests.theme_set'));
    }

    public function disqualify(Request $request, string $week, string $id): RedirectResponse
    {
        return $this->judge($request, $week, $id, true);
    }

    public function requalify(Request $request, string $week, string $id): RedirectResponse
    {
        return $this->judge($request, $week, $id, false);
    }

    public function release(Request $request, string $week): RedirectResponse
    {
        return $this->votes($request, $week, 'release');
    }

    public function void(Request $request, string $week): RedirectResponse
    {
        return $this->votes($request, $week, 'void');
    }

    private function judge(Request $request, string $week, string $id, bool $disqualify): RedirectResponse
    {
        $reason = FormInput::confirmed($request) ? $this->reason($request) : null;
        if ($reason === null) {
            return $this->fail('admin.contests.week', ['week' => $week], Text::get('admin.errors.reason_and_confirm'));
        }
        $response = $this->social->judgeEntry($this->actor($request), $week, $id, $disqualify, $reason);
        if (! $response->ok()) {
            return $this->refused($response, 'admin.contests.week', ['week' => $week]);
        }
        $this->record($request, $disqualify ? 'contest.disqualify' : 'contest.requalify', 'contest', $week, ['paste_id' => $id, 'reason' => $reason]);

        return $this->done($request, 'admin.contests.week', ['week' => $week], Text::get($disqualify ? 'admin.contests.disqualified' : 'admin.contests.requalified'));
    }

    private function votes(Request $request, string $week, string $action): RedirectResponse
    {
        $reason = FormInput::confirmed($request) ? $this->reason($request) : null;
        $ids = $request->request->all()['votes'] ?? null;
        if ($reason === null) {
            return $this->fail('admin.contests.week', ['week' => $week], Text::get('admin.errors.reason_and_confirm'));
        }
        if (! is_array($ids) || ! array_is_list($ids) || $ids === [] || count($ids) > self::MAX_VOTES) {
            return $this->fail('admin.contests.week', ['week' => $week], Text::get('admin.contests.choose_votes'));
        }
        $chosen = [];
        foreach ($ids as $id) {
            if (! is_string($id) || preg_match(Json::UUID, $id) !== 1) {
                return $this->fail('admin.contests.week', ['week' => $week], Text::get('admin.contests.choose_votes'));
            }
            $chosen[$id] = $id;
        }
        $response = $this->social->judgeVotes($this->actor($request), $week, array_values($chosen), $action, $reason);
        if (! $response->ok()) {
            return $this->refused($response, 'admin.contests.week', ['week' => $week]);
        }
        $changed = Json::int($response->json, 'changed', 0, self::MAX_VOTES);
        $this->record($request, 'contest.votes.'.$action, 'contest', $week, ['count' => $changed, 'reason' => $reason]);

        return $this->done($request, 'admin.contests.week', ['week' => $week], Text::get('admin.contests.votes_'.$action, ['count' => $changed]));
    }

    /** @param array<string, string> $parameters */
    private function refused(CoreResponse $response, string $route, array $parameters): RedirectResponse
    {
        if (! Refusals::refusable($response)) {
            throw CoreFailure::from($response);
        }

        return $this->fail($route, $parameters, Refusals::message($response));
    }
}
