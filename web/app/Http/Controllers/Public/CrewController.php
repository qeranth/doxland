<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Auth\Text;
use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreResponse;
use App\Core\CoreUnavailable;
use App\Core\CrewsApi;
use App\Core\Data\Crew;
use App\Core\Data\CrewViewer;
use App\Core\Data\Json;
use App\Core\Data\UserRef;
use App\Core\FriendsApi;
use App\Core\GroupsApi;
use App\Core\Ids;
use App\Core\PowChallenges;
use App\Http\Controllers\Controller;
use App\Http\Middleware\SecurityHeaders;
use App\Support\CrewText;
use App\Support\Http\FormBack;
use App\Support\Http\JsonBody;
use App\Support\Http\JsonErrors;
use App\Support\Http\Notices;
use App\Support\Metrics;
use App\Support\Nav\Nav;
use App\Support\Refusals;
use App\Support\TextField;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Symfony\Component\HttpFoundation\Response as BaseResponse;
use Throwable;

final class CrewController extends Controller
{
    public const REPORT_REASONS = ['spam', 'harassment', 'impersonation', 'inappropriate', 'targeting', 'other'];

    public const FRIENDS_PICKER = 50;

    public const DRAFT = 'crew_report_draft';

    public const FORM_DRAFT = 'crew_form';

    public const FORM_FIELDS = ['tag', 'name', 'description', 'join_policy'];

    public const KEY_MATERIAL = '/\A[A-Za-z0-9_-]{16,2048}\z/';

    public const MAX_JSON_BYTES = 8192;

    public function __construct(
        private readonly CrewsApi $crews,
        private readonly CoreClient $core,
        private readonly PowChallenges $pow,
        private readonly Metrics $metrics,
        private readonly GroupsApi $groups,
        private readonly FriendsApi $friends,
    ) {}

    public function show(Request $request, string $tag, ?string $cursor = null): Response
    {
        $actor = Actor::fromRequest($request);
        [$crew, $viewer] = $this->load($actor, $tag);
        $pastes = $this->crews->pastes($actor, $tag, $cursor, $viewer->isMember());
        if ($viewer->isMember()) {
            SecurityHeaders::allowCryptoWorker($request);
            Nav::classify($request, 'protected');
        }

        return $this->noindex(response()->view('crew.show', [
            'crew' => ['id' => $crew->id] + $crew->view(),
            'viewer' => $viewer->view(),
            'pastes' => $pastes->items,
            'next' => $pastes->next === null ? null : route('crew.show.after', ['tag' => $tag, 'cursor' => $pastes->next]),
            'isFirst' => $cursor === null,
            'cryptoWorker' => $viewer->isMember(),
        ]));
    }

    public function members(Request $request, string $tag, ?string $cursor = null): Response
    {
        $actor = Actor::fromRequest($request);
        [$crew, $viewer] = $this->load($actor, $tag);
        $list = $this->crews->members($actor, $tag, $cursor, $viewer->isAdmin());
        if ($viewer->isAdmin()) {
            SecurityHeaders::allowCryptoWorker($request);
        }
        if ($viewer->isMember()) {
            Nav::classify($request, 'protected');
        }

        return $this->noindex(response()->view('crew.members', [
            'crew' => ['id' => $crew->id] + $crew->view(),
            'viewer' => $viewer->view(),
            'members' => $list['members'],
            'invites' => $list['invites'] ?? [],
            'requests' => $list['requests'] ?? [],
            'next' => $list['next'] === null ? null : route('crew.members.after', ['tag' => $tag, 'cursor' => $list['next']]),
            'cryptoWorker' => $viewer->isAdmin(),
            'friends' => $viewer->isAdmin() && $cursor === null ? $this->invitable($actor) : [],
        ]));
    }

    public function chat(Request $request, string $tag): Response
    {
        $actor = Actor::fromRequest($request);
        [$crew, $viewer] = $this->load($actor, $tag);
        if (! $viewer->isMember() || $crew->state !== 'active') {
            throw CoreFailure::notFound();
        }
        $gid = $this->groups->crewChat($actor, $crew->tag) ?? throw CoreFailure::notFound();
        $group = $this->groups->group($actor, $gid) ?? throw CoreFailure::notFound();
        if ($group->summary->family !== 'crew' || $group->summary->crewTag !== $crew->tag || $group->summary->state !== 'member') {
            throw CoreUnavailable::malformed('crew_chat');
        }
        SecurityHeaders::allowCryptoWorker($request);
        SecurityHeaders::allowBlobImages($request);
        Nav::classify($request, 'protected');
        if ($group->summary->unread) {
            GroupsApi::forgetUnread($request->session());
        }

        return $this->noindex(response()->view('crew.chat', [
            'crew' => ['id' => $crew->id] + $crew->view(),
            'viewer' => $viewer->view(),
            'group' => $group->toArray(),
            'cryptoWorker' => true,
        ]));
    }

    /** @return list<UserRef> */
    private function invitable(Actor $actor): array
    {
        try {
            $page = $this->friends->crewInvitable($actor);
        } catch (Throwable $exception) {
            $this->metrics->degraded('core', 'crew_friends', $exception);

            return [];
        }
        $out = [];
        foreach ($page->items as $friend) {
            if ($friend->user->crewTag() === null && count($out) < self::FRIENDS_PICKER) {
                $out[] = $friend->user;
            }
        }

        return $out;
    }

    public function create(Request $request): Response
    {
        $actor = Actor::fromRequest($request);
        $draft = $request->session()->get(self::FORM_DRAFT);

        return response()->view('crew.new', [
            'crew' => null,
            'viewer' => null,
            'already' => $this->crews->myTag($request->session(), $actor),
            'values' => self::values(is_array($draft) ? $draft : []),
        ]);
    }

    public function store(Request $request): RedirectResponse
    {
        $actor = Actor::fromRequest($request);
        $values = self::values($request->request->all());
        [$fields, $errors] = self::fields($request, true);
        if ($errors !== []) {
            $this->count('create', 'invalid');

            return redirect()->route('crews.new', [], 303)->withErrors($errors)->with(self::FORM_DRAFT, $values);
        }
        $response = $this->crews->create($actor, $fields);
        CrewsApi::forgetTag($request->session());
        if ($response->status !== 201) {
            $this->count('create', 'refused');

            return $this->refused($response, redirect()->route('crews.new', [], 303)->with(self::FORM_DRAFT, $values), 'tag');
        }
        $this->count('create', 'created');
        $tag = Json::string(Json::object($response->json, 'crew'), 'tag', CrewText::TAG);
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('community.settings.saved')]);

        return redirect()->route('crew.show', ['tag' => $tag], 303);
    }

    public function settings(Request $request, string $tag): Response
    {
        $actor = Actor::fromRequest($request);
        [$crew, $viewer] = $this->load($actor, $tag);
        if (! $viewer->isAdmin()) {
            throw CoreFailure::forbidden('crew_forbidden');
        }
        $members = $viewer->role === 'owner' ? $this->crews->members($actor, $tag, null, true)['members'] : [];

        return $this->noindex(response()->view('crew.settings', [
            'crew' => ['id' => $crew->id] + $crew->view(),
            'viewer' => $viewer->view(),
            'members' => $members,
        ]));
    }

    public function update(Request $request, string $tag): RedirectResponse
    {
        $actor = Actor::fromRequest($request);
        [$crew, $viewer] = $this->load($actor, $tag);
        if (! $viewer->isAdmin()) {
            throw CoreFailure::forbidden('crew_forbidden');
        }
        [$fields, $errors] = self::fields($request, $viewer->role === 'owner');
        if ($errors !== []) {
            $this->count('update', 'invalid');

            return redirect()->route('crew.settings', ['tag' => $tag], 303)->withErrors($errors);
        }
        $changed = [];
        $current = ['name' => $crew->name ?? '', 'description' => $crew->description ?? '', 'join_policy' => $crew->joinPolicy];
        if ($viewer->role === 'owner') {
            $current['tag'] = $crew->tag;
        }
        foreach ($current as $key => $value) {
            if ($fields[$key] !== $value) {
                $changed[$key] = $fields[$key];
            }
        }
        if ($changed === []) {
            return redirect()->route('crew.settings', ['tag' => $tag], 303);
        }
        $response = $this->crews->update($actor, $tag, $changed);
        if (! $response->ok()) {
            $this->count('update', 'refused');

            return $this->refused($response, redirect()->route('crew.settings', ['tag' => $tag], 303), array_key_first($changed) ?? 'name');
        }
        CrewsApi::forgetTag($request->session());
        $this->count('update', 'saved');
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('community.settings.saved')]);

        return redirect()->route('crew.settings', ['tag' => $changed['tag'] ?? $tag], 303);
    }

    public function join(Request $request, string $tag): RedirectResponse|JsonResponse
    {
        return $this->simple($request, $tag, 'join', 'join');
    }

    public function decline(Request $request, string $tag): RedirectResponse|JsonResponse
    {
        return $this->simple($request, $tag, 'decline-invite', 'decline');
    }

    public function ask(Request $request, string $tag): RedirectResponse|JsonResponse
    {
        return $this->simple($request, $tag, 'ask', 'ask');
    }

    public function leave(Request $request, string $tag): RedirectResponse|JsonResponse
    {
        if (! $request->expectsJson() && $request->request->get('confirm') !== '1') {
            return redirect()->route('crew.show', ['tag' => Ids::tag($tag)], 303);
        }

        return $this->simple($request, $tag, 'leave', 'leave');
    }

    public function invite(Request $request, string $tag): RedirectResponse|JsonResponse
    {
        $actor = Actor::fromRequest($request);
        $body = $this->keyed($request);
        if ($body === null) {
            return $this->invalid($request, $tag, 'username');
        }
        $response = $this->crews->invite($actor, Ids::tag($tag), $body);

        return $this->done($request, $tag, 'invite', $response, 'crew.members');
    }

    public function cancel(Request $request, string $tag, string $username): RedirectResponse|JsonResponse
    {
        return $this->done($request, $tag, 'cancel', $this->crews->cancelInvite(Actor::fromRequest($request), Ids::tag($tag), $username), 'crew.members');
    }

    public function accept(Request $request, string $tag, string $username): RedirectResponse|JsonResponse
    {
        $body = $request->expectsJson() ? $this->keyed($request, $username) : [];
        if ($body === null) {
            return $this->invalid($request, $tag, 'username');
        }
        unset($body['username']);

        return $this->done($request, $tag, 'accept', $this->crews->decideRequest(Actor::fromRequest($request), Ids::tag($tag), $username, true, $body), 'crew.members');
    }

    public function refuse(Request $request, string $tag, string $username): RedirectResponse|JsonResponse
    {
        return $this->done($request, $tag, 'refuse', $this->crews->decideRequest(Actor::fromRequest($request), Ids::tag($tag), $username, false), 'crew.members');
    }

    public function role(Request $request, string $tag, string $username): RedirectResponse|JsonResponse
    {
        $role = $request->request->get('role');
        if (! in_array($role, ['admin', 'member'], true) || (! $request->expectsJson() && $request->request->get('confirm') !== '1')) {
            return $this->invalid($request, $tag, 'role');
        }

        return $this->done($request, $tag, 'role', $this->crews->setRole(Actor::fromRequest($request), Ids::tag($tag), $username, (string) $role), 'crew.members');
    }

    public function remove(Request $request, string $tag, string $username): RedirectResponse|JsonResponse
    {
        if (! $request->expectsJson() && $request->request->get('confirm') !== '1') {
            return redirect()->route('crew.members', ['tag' => Ids::tag($tag)], 303);
        }

        return $this->done($request, $tag, 'remove', $this->crews->remove(Actor::fromRequest($request), Ids::tag($tag), $username), 'crew.members');
    }

    public function transfer(Request $request, string $tag): RedirectResponse|JsonResponse
    {
        $username = $request->request->get('username');
        if (! is_string($username) || preg_match(Json::USERNAME, $username) !== 1 || $request->request->get('confirm') !== '1') {
            return $this->invalid($request, $tag, 'username');
        }

        return $this->done($request, $tag, 'transfer', $this->crews->transfer(Actor::fromRequest($request), Ids::tag($tag), $username), 'crew.settings');
    }

    public function destroy(Request $request, string $tag): RedirectResponse
    {
        if ($request->request->get('confirm') !== '1') {
            return redirect()->route('crew.settings', ['tag' => Ids::tag($tag)], 303);
        }
        $response = $this->crews->delete(Actor::fromRequest($request), Ids::tag($tag));
        CrewsApi::forgetTag($request->session());
        if (! $response->ok()) {
            $this->count('delete', 'refused');

            return $this->refused($response, redirect()->route('crew.settings', ['tag' => $tag], 303), 'crew');
        }
        $this->count('delete', 'deleted');
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('community.settings.saved')]);

        return redirect()->route('account.crew', [], 303);
    }

    public function report(Request $request, string $tag): Response
    {
        $actor = Actor::fromRequest($request);
        [$crew] = $this->load($actor, $tag);
        $draft = $request->session()->get(self::DRAFT);

        return $this->noindex(response()->view('crew.report', [
            'crew' => ['id' => $crew->id] + $crew->view(),
            'viewer' => null,
            'target' => 'crew',
            'reasons' => self::REPORT_REASONS,
            'draftReason' => is_array($draft) && is_string($draft['reason'] ?? null) ? $draft['reason'] : '',
            'draftDetails' => is_array($draft) && is_string($draft['details'] ?? null) ? $draft['details'] : '',
            'challenge' => $actor->isUser() ? null : $this->pow->issue('report', $actor),
            'guest' => ! $actor->isUser(),
        ]));
    }

    public function storeReport(Request $request, string $tag): BaseResponse|RedirectResponse
    {
        $actor = Actor::fromRequest($request);
        [$crew] = $this->load($actor, $tag);
        $reason = $request->request->get('reason');
        $raw = $request->request->get('details');
        $field = TextField::block($raw, 0, ReportController::DETAILS_MAX_CHARS);
        $details = $field->value ?? '';
        $draft = ['details' => mb_substr(is_string($raw) && mb_check_encoding($raw, 'UTF-8') ? $raw : '', 0, ReportController::DETAILS_MAX_CHARS), 'reason' => is_string($reason) ? $reason : ''];
        $errors = [];
        if (! is_string($reason) || ! in_array($reason, self::REPORT_REASONS, true)) {
            $errors['reason'] = Text::get('public.errors.report_reason');
        }
        if (! $field->ok()) {
            $errors['details'] = $field->error === 'too_long'
                ? Text::get('public.errors.report_details_too_long', ['max' => ReportController::DETAILS_MAX_CHARS])
                : Text::get('public.errors.report_details_invalid');
        }
        $pow = null;
        if (! $actor->isUser()) {
            $pow = PowChallenges::solution($request->request->get('pow_challenge'), $request->request->get('pow_nonce'), 'report');
            if ($pow === false) {
                $errors['pow'] = Text::get('public.errors.pow_invalid');
                $pow = null;
            }
        }
        if ($errors !== []) {
            $this->count('report', 'invalid');

            return $this->reportBack($request, $tag, $errors, $draft);
        }
        $response = $this->core->post('/reports', [
            'target' => 'crew',
            'crew_id' => $crew->id,
            'paste_id' => null,
            'collection_id' => null,
            'comment_id' => null,
            'reason' => $reason,
            'details' => $details,
            'pow' => $pow,
            'review_token' => null,
        ], $actor);
        if ($response->status === 201 || ($response->status === 409 && $response->errorCode() === 'duplicate_report')) {
            $this->count('report', $response->status === 201 ? 'filed' : 'duplicate');
            Notices::flash($request, $response->status === 201 ? 'crew_report_filed' : 'report_duplicate');

            return redirect()->route('crew.show', ['tag' => $tag], 303);
        }
        $this->count('report', 'refused');

        return match (true) {
            $response->status === 422 && $response->errorCode() === 'pow_invalid' => $this->reportBack($request, $tag, ['pow' => Text::get('public.errors.pow_invalid')], $draft),
            $response->status === 422 => $this->reportBack($request, $tag, ['details' => Text::get('public.errors.report_invalid')], $draft),
            $response->status === 429 => $this->reportBack($request, $tag, ['reason' => Text::get('public.errors.rate_limited', ['seconds' => max(1, $response->retryAfter() ?? 60)])], $draft, 429),
            default => throw CoreFailure::from($response),
        };
    }

    /**
     * @param  array<string, string>  $errors
     * @param  array{details: string, reason: string}  $draft
     */
    private function reportBack(Request $request, string $tag, array $errors, array $draft, int $status = 422): BaseResponse|RedirectResponse
    {
        return FormBack::to($request, route('crew.report', ['tag' => $tag]), $errors, [self::DRAFT => $draft], fn (): Response => $this->report($request, $tag), $status);
    }

    /** @return array{0: Crew, 1: CrewViewer} */
    private function load(Actor $actor, string $tag): array
    {
        $loaded = $this->crews->crew($actor, Ids::tag($tag)) ?? throw CoreFailure::notFound();

        return [$loaded['crew'], $loaded['viewer']];
    }

    /**
     * @param  array<array-key, mixed>  $input
     * @return array{tag: string, name: string, description: string, join_policy: string}
     */
    private static function values(array $input): array
    {
        $string = static fn (string $key, int $max): string => is_string($input[$key] ?? null) && mb_check_encoding($input[$key], 'UTF-8') ? mb_substr($input[$key], 0, $max) : '';

        return [
            'tag' => $string('tag', 5),
            'name' => $string('name', CrewText::NAME_MAX),
            'description' => $string('description', CrewText::DESCRIPTION_MAX),
            'join_policy' => ($input['join_policy'] ?? null) === 'invite' ? 'invite' : 'anyone',
        ];
    }

    /** @return array{0: array{tag: string, name: string, description: string, join_policy: 'anyone'|'invite'}, 1: array<string, string>} */
    private static function fields(Request $request, bool $withTag): array
    {
        $errors = [];
        $tag = CrewText::tag($request->request->get('tag'));
        if ($withTag && $tag === null) {
            $errors['tag'] = Text::code('crew_tag_invalid');
        }
        $name = CrewText::name($request->request->get('name'));
        if ($name === null) {
            $errors['name'] = Text::code('crew_name_invalid');
        }
        $description = CrewText::description($request->request->get('description'));
        if ($description === null) {
            $errors['description'] = Text::code('invalid');
        }
        $policy = match ($request->request->get('join_policy')) {
            'anyone', null => 'anyone',
            'invite' => 'invite',
            default => null,
        };
        if ($policy === null) {
            $errors['join_policy'] = Text::code('invalid');
        }

        return [['tag' => $tag ?? '', 'name' => $name ?? '', 'description' => $description ?? '', 'join_policy' => $policy ?? 'anyone'], $errors];
    }

    /** @return array<string, mixed>|null */
    private function keyed(Request $request, ?string $username = null): ?array
    {
        if (! $request->expectsJson()) {
            $name = $request->request->get('username');
            $name = is_string($name) ? mb_strtolower(trim($name)) : '';

            return preg_match(Json::USERNAME, $name) === 1 ? ['username' => $name] : null;
        }
        $body = JsonBody::object($request, self::MAX_JSON_BYTES, 2);
        if ($body === null || ! JsonBody::only($body, ['username', 'entry', 'grant'])) {
            return null;
        }
        $name = $body['username'] ?? $username;
        $entry = $body['entry'] ?? null;
        $grant = $body['grant'] ?? null;
        if (! is_string($name) || preg_match(Json::USERNAME, $name) !== 1 || ($username !== null && $name !== $username)
            || ($entry !== null && (! is_string($entry) || preg_match(self::KEY_MATERIAL, $entry) !== 1))
            || ($grant !== null && (! is_string($grant) || preg_match(self::KEY_MATERIAL, $grant) !== 1))
            || ($grant !== null && $entry === null)) {
            return null;
        }

        return ['username' => $name, 'entry' => $entry, 'grant' => $grant];
    }

    private function simple(Request $request, string $tag, string $action, string $metric): RedirectResponse|JsonResponse
    {
        $response = $this->crews->act(Actor::fromRequest($request), Ids::tag($tag), $action);
        CrewsApi::forgetTag($request->session());

        return $this->done($request, $tag, $metric, $response, in_array($action, ['join', 'leave', 'decline-invite'], true) ? 'account.crew' : 'crew.show');
    }

    private function done(Request $request, string $tag, string $action, CoreResponse $response, string $route): RedirectResponse|JsonResponse
    {
        $json = $request->expectsJson();
        if (! $response->ok()) {
            $this->count($action, 'refused');
            if ($json) {
                return JsonErrors::of($response);
            }

            return $this->refused($response, $this->to($route, $tag), 'crew');
        }
        $this->count($action, 'done');
        if ($json) {
            return response()->json(['ok' => true], 200, ['Cache-Control' => 'no-store, private']);
        }
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('community.settings.saved')]);

        return $this->to($route, $tag);
    }

    private function invalid(Request $request, string $tag, string $field): RedirectResponse|JsonResponse
    {
        $this->count('input', 'invalid');
        if ($request->expectsJson()) {
            return JsonErrors::code(422, 'invalid');
        }

        return redirect()->route('crew.members', ['tag' => Ids::tag($tag)], 303)->withErrors([$field => Text::code('invalid')]);
    }

    private function to(string $route, string $tag): RedirectResponse
    {
        return $route === 'account.crew' ? redirect()->route('account.crew', [], 303) : redirect()->route($route, ['tag' => Ids::tag($tag)], 303);
    }

    private function refused(CoreResponse $response, RedirectResponse $back, string $field): RedirectResponse
    {
        if (! Refusals::refusable($response)) {
            throw CoreFailure::from($response);
        }
        $fields = $response->fieldErrors();
        $errors = [];
        foreach ($fields as $name => $codes) {
            $shown = in_array($name, self::FORM_FIELDS, true) ? $name : $field;
            $errors[$shown] ??= Text::forCode('common.errors.codes.', $codes[0], 'validation.codes.invalid');
        }

        return $back->withErrors($errors === [] ? [$field => Refusals::message($response)] : $errors);
    }

    private function noindex(Response $response): Response
    {
        $response->headers->set('X-Robots-Tag', 'noindex');

        return $response;
    }

    private function count(string $action, string $result): void
    {
        $this->metrics->increment('doxland_web_crews_total', ['action' => $action, 'result' => $result]);
    }
}
