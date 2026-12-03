<?php

declare(strict_types=1);

namespace App\Http\Controllers\Account;

use App\Auth\CurrentUser;
use App\Auth\Text;
use App\Core\Actor;
use App\Core\CoreFailure;
use App\Core\Data\Group;
use App\Core\Data\GroupMember;
use App\Core\Data\GroupSummary;
use App\Core\Data\UserRef;
use App\Core\FriendsApi;
use App\Core\GroupsApi;
use App\Http\Controllers\Controller;
use App\Support\Http\JsonBody;
use App\Support\Http\JsonErrors;
use App\Support\Metrics;
use App\Support\Nav\Nav;
use App\Support\Refusals;
use App\Support\TextField;
use Carbon\CarbonImmutable;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\RedirectResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Throwable;

final class GroupsController extends Controller
{
    public const REPORT_REASONS = ['harassment', 'spam', 'illegal', 'targeting', 'other'];

    public const NOTE_MAX = 500;

    public const MAX_REPORT_BYTES = 393_216;

    public const MAX_ITEM_MEMBERS = 12;

    public const MAX_ITEM_STRING = 30_000;

    public const ITEM_KEY = '/\A[a-z][a-z0-9_]{0,23}\z/';

    public const ARMORED = '/\A[A-Za-z0-9_-]{1,'.self::MAX_ITEM_STRING.'}\z/';

    public const PICKER = 99;

    public const PICKER_PAGES = 3;

    public const NEW_ACCOUNT_DAYS = 7;

    public function __construct(
        private readonly GroupsApi $groups,
        private readonly FriendsApi $friends,
        private readonly Metrics $metrics,
    ) {}

    public function index(Request $request, ?string $cursor = null): Response
    {
        $actor = Actor::fromRequest($request);
        $page = $this->groups->groups($actor, 'member', $cursor);
        $invites = $cursor === null ? $this->invitations($actor) : null;
        Nav::classify($request, 'protected');

        return response()->view('community.groups.index', [
            'groups' => array_map(static fn (GroupSummary $group): array => $group->toArray(), $page->items),
            'invites' => $invites,
            'next' => $page->next === null ? null : route('groups.after', ['cursor' => $page->next]),
            'isFirst' => $cursor === null,
            'me' => CurrentUser::of($request)->id,
        ]);
    }

    public function invites(Request $request): Response
    {
        $page = $this->groups->groups(Actor::fromRequest($request), 'invited', null);
        Nav::classify($request, 'protected');

        return response()->view('community.groups.invites', [
            'invites' => array_map(static fn (GroupSummary $group): array => $group->toArray(), $page->items),
            'next' => null,
            'me' => CurrentUser::of($request)->id,
        ]);
    }

    public function create(Request $request): Response
    {
        $actor = Actor::fromRequest($request);
        $user = CurrentUser::of($request);
        Nav::classify($request, 'protected');

        return response()->view('community.groups.new', [
            'friends' => $this->picker($actor, []),
            'tooNew' => $user->created_at->greaterThan(CarbonImmutable::now()->subDays(self::NEW_ACCOUNT_DAYS)),
            'me' => $user->id,
        ]);
    }

    public function show(Request $request, string $gid): Response
    {
        $group = $this->member(Actor::fromRequest($request), $gid);
        Nav::classify($request, 'protected');
        if ($group->summary->unread) {
            GroupsApi::forgetUnread($request->session());
        }

        return response()->view('community.groups.show', $this->view($request, $group));
    }

    public function members(Request $request, string $gid, ?string $cursor = null): Response
    {
        $actor = Actor::fromRequest($request);
        $group = $this->member($actor, $gid);
        $page = $this->groups->members($actor, $gid, $cursor);
        Nav::classify($request, 'protected');
        $members = array_map(static fn (GroupMember $member): array => [
            'user' => $member->user,
            'role' => $member->role,
            'state' => $member->state,
            'joined_day' => $member->joined,
        ], $page->items);
        $taken = array_map(static fn (GroupMember $member): string => $member->user->username, $page->items);

        return response()->view('community.groups.members', $this->view($request, $group) + [
            'members' => $members,
            'friends' => $group->summary->canManage() && $group->summary->family === 'group' ? $this->picker($actor, $taken) : [],
            'next' => $page->next === null ? null : route('groups.members.after', ['gid' => $gid, 'cursor' => $page->next]),
        ]);
    }

    public function settings(Request $request, string $gid): Response
    {
        $group = $this->member(Actor::fromRequest($request), $gid);
        if (! $group->summary->canManage() || $group->summary->family !== 'group') {
            throw CoreFailure::forbidden('group_forbidden');
        }
        Nav::classify($request, 'protected');

        return response()->view('community.groups.settings', $this->view($request, $group));
    }

    public function report(Request $request, string $gid): Response
    {
        $group = $this->member(Actor::fromRequest($request), $gid);
        Nav::classify($request, 'protected');

        return response()->view('community.groups.report', $this->view($request, $group) + ['reasons' => self::REPORT_REASONS]);
    }

    public function storeReport(Request $request, string $gid): JsonResponse
    {
        $actor = Actor::fromRequest($request);
        $gid = GroupsApi::gid($gid);
        $body = JsonBody::object($request, self::MAX_REPORT_BYTES, 4);
        $report = $body === null ? null : self::reportBody($body);
        if ($report === null) {
            $this->count('report', 'invalid');

            return JsonErrors::code(422, 'invalid');
        }
        $response = $this->groups->report($actor, $gid, $report);
        if ($response->status !== 201 && $response->status !== 200) {
            $this->count('report', $response->errorCode() === 'duplicate_report' ? 'duplicate' : 'refused');

            return Refusals::json($response);
        }
        $this->count('report', 'filed');
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('public.report.filed')]);

        return response()->json(['ok' => true], 201, ['Cache-Control' => 'no-store, private']);
    }

    public function act(Request $request, string $gid, string $action): RedirectResponse|JsonResponse
    {
        if (! in_array($action, GroupsApi::ACTIONS, true)) {
            throw CoreFailure::notFound();
        }
        $gid = GroupsApi::gid($gid);
        $response = $this->groups->act(Actor::fromRequest($request), $gid, $action);
        GroupsApi::forgetUnread($request->session());
        $json = $request->expectsJson();
        if (! $response->ok()) {
            $this->count($action, 'refused');
            if ($json) {
                return Refusals::json($response);
            }
            if (! Refusals::refusable($response) || $response->status === 404) {
                throw CoreFailure::from($response);
            }
            $request->session()->flash('notice', ['type' => 'error', 'text' => Refusals::message($response)]);

            return redirect()->route('groups.show', ['gid' => $gid], 303);
        }
        $this->count($action, 'done');
        if ($json) {
            return response()->json(['muted' => $action === 'mute'], 200, ['Cache-Control' => 'no-store, private']);
        }
        $request->session()->flash('notice', ['type' => 'ok', 'text' => Text::get('community.settings.saved')]);

        return redirect()->route('groups.show', ['gid' => $gid], 303);
    }

    /**
     * @param  array<string, mixed>  $body
     * @return array{reason: string, note: string, kind: 'messages'|'state', items: list<array<string, mixed>>}|null
     */
    public static function reportBody(array $body): ?array
    {
        if (! JsonBody::only($body, ['reason', 'note', 'kind', 'items'])) {
            return null;
        }
        $reason = $body['reason'] ?? null;
        $kind = $body['kind'] ?? null;
        $note = TextField::block($body['note'] ?? '', 0, self::NOTE_MAX);
        $items = $body['items'] ?? null;
        if (! is_string($reason) || ! in_array($reason, self::REPORT_REASONS, true) || ! in_array($kind, ['messages', 'state'], true) || ! $note->ok() || ! is_array($items) || ! array_is_list($items)
            || $items === [] || count($items) > GroupsApi::MAX_REPORT_ITEMS) {
            return null;
        }
        $clean = [];
        foreach ($items as $raw) {
            $item = self::item($raw);
            if ($item === null) {
                return null;
            }
            $clean[] = $item;
        }

        return ['reason' => $reason, 'note' => (string) $note->value, 'kind' => $kind, 'items' => $clean];
    }

    /** @return array<string, mixed>|null */
    private static function item(mixed $raw): ?array
    {
        if (! is_array($raw) || array_is_list($raw) || count($raw) > self::MAX_ITEM_MEMBERS) {
            return null;
        }
        $item = [];
        foreach ($raw as $key => $value) {
            if (! is_string($key) || preg_match(self::ITEM_KEY, $key) !== 1) {
                return null;
            }
            $valid = (is_int($value) && $value >= 0 && $value <= 9_007_199_254_740_991)
                || (is_string($value) && (preg_match(self::ARMORED, $value) === 1 || preg_match(GroupSummary::GID, $value) === 1));
            if (! $valid) {
                return null;
            }
            $item[$key] = $value;
        }

        return $item;
    }

    /** @return array<string, mixed> */
    private function view(Request $request, Group $group): array
    {
        return [
            'group' => $group->toArray(),
            'viewer' => ['role' => $group->summary->role, 'can_manage' => $group->summary->canManage()],
            'me' => CurrentUser::of($request)->id,
        ];
    }

    private function member(Actor $actor, string $gid): Group
    {
        $group = $this->groups->group($actor, GroupsApi::gid($gid));
        if ($group === null || $group->summary->state !== 'member' || $group->summary->family !== 'group') {
            throw CoreFailure::notFound();
        }

        return $group;
    }

    private function invitations(Actor $actor): ?int
    {
        try {
            return count($this->groups->groups($actor, 'invited', null)->items);
        } catch (Throwable $exception) {
            $this->metrics->degraded('core', 'group_invites', $exception);

            return null;
        }
    }

    /**
     * @param  list<string>  $taken
     * @return list<UserRef>
     */
    private function picker(Actor $actor, array $taken): array
    {
        $out = [];
        $cursor = null;
        $pages = 0;
        try {
            do {
                $page = $this->friends->friends($actor, $cursor);
                foreach ($page->items as $friend) {
                    if (! in_array($friend->user->username, $taken, true) && count($out) < self::PICKER) {
                        $out[] = $friend->user;
                    }
                }
                $cursor = $page->next;
            } while ($cursor !== null && count($out) < self::PICKER && ++$pages < self::PICKER_PAGES);
        } catch (Throwable $exception) {
            $this->metrics->degraded('core', 'friends_picker', $exception);
        }

        return $out;
    }

    private function count(string $action, string $result): void
    {
        $this->metrics->increment('doxland_web_groups_total', ['action' => $action, 'result' => $result]);
    }
}
