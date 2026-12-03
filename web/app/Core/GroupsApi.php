<?php

declare(strict_types=1);

namespace App\Core;

use App\Core\Admin\Data\Report;
use App\Core\Admin\Moderation;
use App\Core\Data\Group;
use App\Core\Data\GroupMember;
use App\Core\Data\GroupSummary;
use App\Core\Data\Json;
use App\Core\Data\ModGroup;
use App\Core\Data\Page;
use App\Core\Data\UserRef;
use App\Support\Metrics;
use App\Support\SessionCount;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Session\Session;
use InvalidArgumentException;
use Throwable;

final readonly class GroupsApi
{
    public const PAGE = 30;

    public const MEMBERS_PAGE = 100;

    public const MOD_PAGE = 50;

    public const MAX_UNREAD = 200;

    public const ACTIONS = ['mute', 'unmute'];

    public const MOD_ACTIONS = ['suspend', 'lift'];

    public const UNREAD_SESSION = 'doxland.groups_unread';

    public const UNREAD_TTL = 30;

    public const ITEM_KINDS = ['message', 'state'];

    public const MAX_REPORT_ITEMS = 10;

    public function __construct(
        private CoreClient $core,
        private Metrics $metrics,
        private CountsApi $counts,
    ) {}

    /**
     * @param  'member'|'invited'  $state
     * @return Page<GroupSummary>
     */
    public function groups(Actor $actor, string $state, ?string $cursor): Page
    {
        if (! $actor->isUser() || ! in_array($state, GroupSummary::STATES, true)) {
            throw new InvalidArgumentException('Unknown group list.');
        }
        $response = $this->core->get('/groups', ['state' => $state] + Ids::page($cursor, self::PAGE), $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        Json::exact($response->json, ['items', 'next'], 'groups');
        $page = Page::fromArray($response->json, static fn (array $items): array => GroupSummary::listFrom($items, self::PAGE));
        foreach ($page->items as $group) {
            if ($group->state !== $state || $group->family !== 'group') {
                throw CoreUnavailable::malformed('groups');
            }
        }

        return $page;
    }

    public function group(Actor $actor, string $gid): ?Group
    {
        $response = $this->core->get('/groups/'.self::gid($gid), [], $actor);
        if ($response->status === 404) {
            return null;
        }
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return Group::fromArray($response->json, $gid);
    }

    /** @return Page<GroupMember> */
    public function members(Actor $actor, string $gid, ?string $cursor): Page
    {
        $response = $this->core->get('/groups/'.self::gid($gid).'/members', Ids::page($cursor, self::MEMBERS_PAGE), $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        Json::exact($response->json, ['items', 'next'], 'group_members');

        return Page::fromArray($response->json, static fn (array $items): array => GroupMember::listFrom($items, self::MEMBERS_PAGE));
    }

    public function act(Actor $actor, string $gid, string $action): CoreResponse
    {
        if (! in_array($action, self::ACTIONS, true)) {
            throw new InvalidArgumentException('Unknown group action.');
        }

        return $this->core->post('/groups/'.self::gid($gid).'/'.$action, [], $actor);
    }

    /** @param array{reason: string, note: string, kind: 'messages'|'state', items: list<array<string, mixed>>} $report */
    public function report(Actor $actor, string $gid, array $report): CoreResponse
    {
        if (! $actor->isUser()) {
            throw new InvalidArgumentException('Only accounts report groups.');
        }

        return $this->core->post('/groups/'.self::gid($gid).'/report', $report, $actor);
    }

    public function crewChat(Actor $actor, string $tag): ?string
    {
        $response = $this->core->get('/crews/'.Ids::tag($tag).'/chat', [], $actor);
        if ($response->status === 404 || $response->status === 403) {
            return null;
        }
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        Json::exact($response->json, ['gid'], 'crew_chat');

        return Json::string($response->json, 'gid', GroupSummary::GID);
    }

    public function recentUnread(Session $session, Actor $actor): ?int
    {
        if (! $actor->isUser() || $actor->userId === null || config('doxland.messages') !== 'on') {
            return null;
        }
        $cached = SessionCount::read($session, self::UNREAD_SESSION, $actor->userId, self::UNREAD_TTL, self::MAX_UNREAD);
        if ($cached !== false) {
            return $cached;
        }
        try {
            $unread = $this->counts->fetch($session, $actor)['groups'];
        } catch (Throwable $exception) {
            $this->metrics->degraded('core', 'groups_unread', $exception);
            $unread = null;
            SessionCount::put($session, self::UNREAD_SESSION, $actor->userId, null, self::MAX_UNREAD);
        }

        return $unread;
    }

    public static function forgetUnread(Session $session): void
    {
        $session->forget(self::UNREAD_SESSION);
    }

    /** @return Page<ModGroup> */
    public function modList(Actor $actor, ?string $cursor): Page
    {
        if (! $actor->isStaff()) {
            throw new InvalidArgumentException('Only staff list groups.');
        }
        $response = $this->core->get('/mod/groups', Ids::page($cursor, self::MOD_PAGE), $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        Json::exact($response->json, ['items', 'next'], 'mod_groups');

        return Page::fromArray($response->json, static fn (array $items): array => ModGroup::listFrom($items, self::MOD_PAGE));
    }

    /** @return array{group: ModGroup, reports: list<array{report: Report, items: list<array{kind: 'message'|'state', verified: bool, from: UserRef|null, minute: CarbonImmutable|null}>}>}|null */
    public function modGroup(Actor $actor, string $gid): ?array
    {
        if (! $actor->isStaff()) {
            throw new InvalidArgumentException('Only staff read groups.');
        }
        $response = $this->core->get('/mod/groups/'.self::gid($gid), [], $actor);
        if ($response->status === 404) {
            return null;
        }
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        Json::exact($response->json, ['group', 'reports'], 'mod_group');
        $group = ModGroup::fromArray(Json::object($response->json, 'group'));
        if (! hash_equals($gid, $group->gid)) {
            throw CoreUnavailable::malformed('gid');
        }
        $reports = Json::list($response->json, 'reports');
        if (count($reports) > self::MOD_PAGE) {
            throw CoreUnavailable::malformed('reports');
        }

        return ['group' => $group, 'reports' => array_map(static fn (mixed $raw): array => self::modReport($raw, $gid), $reports)];
    }

    public function close(Actor $actor, string $gid, string $reason): CoreResponse
    {
        if (! $actor->isAdmin()) {
            throw new InvalidArgumentException('Only admins close groups.');
        }

        return $this->core->post('/mod/groups/'.self::gid($gid).'/close', ['reason' => Moderation::reason($reason)], $actor);
    }

    public function suspension(Actor $actor, string $userId, string $action, string $reason): CoreResponse
    {
        if (! $actor->isAdmin() || ! in_array($action, self::MOD_ACTIONS, true)) {
            throw new InvalidArgumentException('Unknown group suspension.');
        }

        return $this->core->post('/mod/group-suspensions/'.Ids::uuid($userId).'/'.$action, ['reason' => Moderation::reason($reason)], $actor);
    }

    public static function gid(string $gid): string
    {
        return preg_match(GroupSummary::GID, $gid) === 1 ? $gid : throw CoreFailure::notFound();
    }

    /** @return array{report: Report, items: list<array{kind: 'message'|'state', verified: bool, from: UserRef|null, minute: CarbonImmutable|null}>} */
    private static function modReport(mixed $raw, string $gid): array
    {
        $data = Json::asObject($raw, 'group_report');
        Json::exact($data, ['report', 'items'], 'group_report');
        $report = Report::fromArray(Json::object($data, 'report'));
        if ($report->groupId === null || ! hash_equals($gid, $report->groupId)) {
            throw CoreUnavailable::malformed('group_report');
        }
        $items = Json::list($data, 'items');
        if ($items === [] || count($items) > self::MAX_REPORT_ITEMS) {
            throw CoreUnavailable::malformed('items');
        }
        $out = [];
        foreach ($items as $item) {
            $fields = Json::asObject($item, 'group_report_item');
            Json::exact($fields, ['kind', 'verified', 'from', 'minute'], 'group_report_item');
            $out[] = [
                'kind' => Json::enum($fields, 'kind', self::ITEM_KINDS),
                'verified' => Json::bool($fields, 'verified'),
                'from' => $fields['from'] === null ? null : UserRef::fromArray(Json::object($fields, 'from')),
                'minute' => Json::nullableTime($fields, 'minute'),
            ];
        }

        return ['report' => $report, 'items' => $out];
    }
}
