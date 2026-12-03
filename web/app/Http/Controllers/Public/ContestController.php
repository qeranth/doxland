<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Auth\FormInput;
use App\Auth\Text;
use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\Contest;
use App\Core\Data\Json;
use App\Core\Data\Page;
use App\Core\Data\PasteMeta;
use App\Core\SocialApi;
use App\Http\Controllers\Controller;
use App\Http\Middleware\StartSession;
use App\Support\Http\JsonErrors;
use App\Support\Metrics;
use App\Support\Refusals;
use Illuminate\Contracts\Session\Session;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

final class ContestController extends Controller
{
    public const SEED = 'doxland.contest_seed';

    public const ENTRY = 'doxland.contest_entry';

    public const FRESH = 'doxland.contest_entry_fresh';

    public const CANDIDATES = 50;

    public const ENTRY_LINES = 40;

    public function __construct(
        private readonly SocialApi $social,
        private readonly CoreClient $core,
        private readonly Metrics $metrics,
    ) {}

    public function current(Request $request): Response
    {
        return $this->page($request, null);
    }

    public function week(Request $request, string $week): Response
    {
        if (! BrowseController::pastOrCurrentWeek($week)) {
            throw CoreFailure::notFound();
        }

        return $this->page($request, $week);
    }

    public function index(Request $request, ?string $cursor = null): Response
    {
        $page = $this->social->contests(Actor::fromRequest($request), $cursor);

        return response()->view('community.contests', [
            'items' => $page->items,
            'next' => $page->next === null ? null : route('contests.after', ['cursor' => $page->next]),
        ]);
    }

    public function enter(Request $request, string $week): Response|RedirectResponse
    {
        $actor = Actor::fromRequest($request);
        $contest = $this->contest($request, $actor, $week);
        if ($contest->state !== 'entry') {
            return $this->notice($request, $week, 'error', Text::get('common.errors.codes.contest_closed'));
        }

        return response()->view('community.enter', [
            'contest' => $contest,
            'candidates' => $this->candidates($actor, $contest),
        ]);
    }

    public function store(Request $request, string $week): RedirectResponse
    {
        $actor = Actor::fromRequest($request);
        if ($request->request->get('new') === '1') {
            $contest = $this->contest($request, $actor, $week);
            if ($contest->state !== 'entry') {
                return $this->notice($request, $week, 'error', Text::get('common.errors.codes.contest_closed'));
            }
            $request->session()->put(self::ENTRY, ['week' => $contest->week, 'theme' => $contest->theme]);
            $request->session()->flash(self::FRESH, true);

            return redirect()->route('paste.new', [], 303);
        }
        $pasteId = $request->request->get('paste_id');
        if (! is_string($pasteId) || preg_match(Json::PASTE_ID, $pasteId) !== 1) {
            return redirect()->route('contest.enter', ['week' => $week], 303)->withErrors(['paste_id' => Text::get('validation.codes.required')]);
        }
        $response = $this->social->enter($actor, $week, $pasteId);
        $this->metrics->increment('doxland_web_social_total', ['action' => 'contest_enter', 'result' => $response->status === 201 ? 'ok' : 'refused']);
        if ($response->status === 201) {
            return $this->notice($request, $week, 'ok', Text::get('community.contest.entered'));
        }
        if (! Refusals::refusable($response)) {
            throw CoreFailure::from($response);
        }

        return redirect()->route('contest.enter', ['week' => $week], 303)->withErrors(['paste_id' => Refusals::message($response)]);
    }

    public function withdraw(Request $request, string $week): RedirectResponse
    {
        if (! FormInput::confirmed($request)) {
            return $this->notice($request, $week, 'error', Text::get('validation.codes.confirm_required'));
        }
        $response = $this->social->withdraw(Actor::fromRequest($request), $week);
        if ($response->ok()) {
            return $this->notice($request, $week, 'ok', Text::get('community.contest.withdrawn'));
        }
        if (! Refusals::refusable($response)) {
            throw CoreFailure::from($response);
        }

        return $this->notice($request, $week, 'error', Refusals::message($response));
    }

    public function vote(Request $request, string $week): RedirectResponse|JsonResponse
    {
        $entry = $request->request->get('entry');
        $json = $request->expectsJson();
        if (! is_string($entry) || ($entry !== 'none' && preg_match(Json::PASTE_ID, $entry) !== 1)) {
            return $json ? JsonErrors::code(422, 'invalid') : $this->notice($request, $week, 'error', JsonErrors::message('invalid'));
        }
        $response = $this->social->vote(Actor::fromRequest($request), $week, $entry === 'none' ? null : $entry);
        $this->metrics->increment('doxland_web_social_total', ['action' => 'vote', 'result' => $response->ok() ? 'ok' : 'refused']);
        if ($response->ok()) {
            $vote = ($response->json['vote'] ?? null) === null ? null : Json::string($response->json, 'vote', Json::PASTE_ID);
            Json::enum($response->json, 'state', ['counted', 'held']);
            if ($vote !== ($entry === 'none' ? null : $entry)) {
                throw CoreUnavailable::malformed('vote');
            }

            return $json ? response()->json(['vote' => $vote, 'recorded' => true]) : $this->notice($request, $week, 'ok', Text::get('community.contest.vote_recorded'));
        }
        if ($json) {
            return Refusals::json($response);
        }
        if (! Refusals::refusable($response)) {
            throw CoreFailure::from($response);
        }

        return $this->notice($request, $week, 'error', Refusals::message($response));
    }

    /** @return array{week: string, theme: string}|null */
    public static function pendingEntry(Session $session): ?array
    {
        $entry = $session->get(self::ENTRY);
        $week = is_array($entry) ? ($entry['week'] ?? null) : null;
        $theme = is_array($entry) ? ($entry['theme'] ?? null) : null;
        if (! is_string($week) || ! is_string($theme) || ! BrowseController::pastOrCurrentWeek($week) || preg_match('/\A[a-z_]{2,32}\z/', $theme) !== 1) {
            $session->forget(self::ENTRY);

            return null;
        }

        return ['week' => $week, 'theme' => $theme];
    }

    private function page(Request $request, ?string $week): Response
    {
        $contest = $this->social->contest(Actor::fromRequest($request), $week, $this->seed($request));
        if (! $contest instanceof Contest) {
            throw CoreFailure::notFound();
        }

        return response()->view('community.contest', [
            'contest' => $contest,
            'week' => $contest->week,
        ]);
    }

    private function contest(Request $request, Actor $actor, string $week): Contest
    {
        if (! BrowseController::pastOrCurrentWeek($week)) {
            throw CoreFailure::notFound();
        }

        return $this->social->contest($actor, $week, $this->seed($request)) ?? throw CoreFailure::notFound();
    }

    /** @return list<PasteMeta> */
    private function candidates(Actor $actor, Contest $contest): array
    {
        $response = $this->core->get('/users/'.$actor->userId.'/pastes', ['limit' => self::CANDIDATES], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $page = Page::fromArray($response->json, PasteMeta::listFrom(...));
        $out = [];
        foreach ($page->items as $paste) {
            if ($paste->ownerId === $actor->userId && $paste->isListable() && ! $paste->isProtected() && $paste->purpose === null
                && $paste->lineCount <= self::ENTRY_LINES
                && $paste->createdAt->greaterThanOrEqualTo($contest->opensAt) && $paste->createdAt->lessThan($contest->entryClosesAt)) {
                $out[] = $paste;
            }
        }

        return $out;
    }

    private function seed(Request $request): ?string
    {
        if (! $request->hasSession() || StartSession::isEphemeral($request)) {
            return null;
        }
        $session = $request->session();
        $seed = $session->get(self::SEED);
        if (! is_string($seed) || preg_match('/\A[0-9a-f]{16}\z/', $seed) !== 1) {
            $seed = bin2hex(random_bytes(8));
            $session->put(self::SEED, $seed);
        }

        return $seed;
    }

    private function notice(Request $request, string $week, string $type, string $text): RedirectResponse
    {
        $request->session()->flash('notice', ['type' => $type, 'text' => $text]);

        return redirect()->route('contest.week', ['week' => $week], 303);
    }
}
