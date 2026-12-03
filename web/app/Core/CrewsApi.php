<?php

declare(strict_types=1);

namespace App\Core;

use App\Core\Admin\Moderation;
use App\Core\Data\AccountCrew;
use App\Core\Data\Crew;
use App\Core\Data\CrewMember;
use App\Core\Data\CrewPaste;
use App\Core\Data\CrewViewer;
use App\Core\Data\Json;
use App\Core\Data\Page;
use App\Core\Data\UserRef;
use App\Support\Metrics;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Session\Session;
use Illuminate\Support\Str;
use InvalidArgumentException;
use Throwable;

final readonly class CrewsApi
{
    public const PAGE = 30;

    public const MOD_PAGE = 50;

    public const MOD_STATUSES = ['held', 'hidden', 'reported'];

    public const PREFIX = '/\A[a-z][a-z0-9]{0,4}\z/';

    public const TAG_SESSION = 'doxland.crew_tag';

    public const TAG_TTL = 60;

    public const MOD_ACTIONS = ['reset-name', 'reset-tag', 'hide', 'unhide', 'remove'];

    public const ACTIONS = [
        'join' => 'invites/accept',
        'decline-invite' => 'invites/decline',
        'ask' => 'requests',
        'leave' => 'leave',
        'transfer' => 'transfer',
    ];

    public function __construct(
        private CoreClient $core,
        private Metrics $metrics,
    ) {}

    /** @return array{crew: Crew, viewer: CrewViewer}|null */
    public function crew(Actor $actor, string $tag): ?array
    {
        $response = $this->core->get('/crews/'.Ids::tag($tag), [], $actor);
        if ($response->status === 404) {
            return null;
        }
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        Json::exact($response->json, ['crew', 'viewer'], 'crew');
        $crew = Crew::fromArray(Json::object($response->json, 'crew'));
        $viewer = $response->json['viewer'] === null
            ? new CrewViewer(null, false, false, false, 0, false)
            : CrewViewer::fromArray(Json::object($response->json, 'viewer'));
        if ($crew->tag !== $tag) {
            throw CoreUnavailable::malformed('tag');
        }

        return ['crew' => $crew, 'viewer' => $viewer];
    }

    /** @return array{members: list<CrewMember>, next: string|null, invites: list<CrewMember>|null, requests: list<CrewMember>|null} */
    public function members(Actor $actor, string $tag, ?string $cursor, bool $admin): array
    {
        $response = $this->core->get('/crews/'.Ids::tag($tag).'/members', Ids::page($cursor, self::PAGE), $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $json = $response->json;
        $members = CrewMember::members(Json::list($json, 'items'));
        if (count($members) > self::PAGE) {
            throw CoreUnavailable::malformed('items');
        }
        $invites = array_key_exists('invites', $json) ? CrewMember::pendingList(Json::list($json, 'invites')) : null;
        $requests = array_key_exists('requests', $json) ? CrewMember::pendingList(Json::list($json, 'requests')) : null;
        if (! $admin && ($invites !== null || $requests !== null)) {
            throw CoreUnavailable::malformed('crew_members');
        }

        return ['members' => $members, 'next' => Json::nullableString($json, 'next', Json::CURSOR), 'invites' => $invites, 'requests' => $requests];
    }

    /** @return Page<CrewPaste> */
    public function pastes(Actor $actor, string $tag, ?string $cursor, bool $member): Page
    {
        $response = $this->core->get('/crews/'.Ids::tag($tag).'/pastes', Ids::page($cursor, self::PAGE), $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return Page::fromArray($response->json, static function (array $items) use ($member): array {
            if (count($items) > self::PAGE) {
                throw CoreUnavailable::malformed('items');
            }

            return array_map(static fn (mixed $item): CrewPaste => CrewPaste::fromArray(Json::asObject($item, 'crew_paste'), $member), $items);
        });
    }

    public function account(Actor $actor): AccountCrew
    {
        $response = $this->core->get('/account/crew', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return AccountCrew::fromArray($response->json);
    }

    public function myTag(Session $session, Actor $actor): ?string
    {
        if (! $actor->isUser()) {
            return null;
        }
        $cached = $session->get(self::TAG_SESSION);
        $now = CarbonImmutable::now()->getTimestamp();
        if (is_array($cached) && ($cached['user'] ?? null) === $actor->userId && is_int($cached['at'] ?? null)
            && $cached['at'] <= $now && $now - $cached['at'] < self::TAG_TTL
            && array_key_exists('tag', $cached) && ($cached['tag'] === null || (is_string($cached['tag']) && preg_match(UserRef::CREW_TAG, $cached['tag']) === 1))) {
            return $cached['tag'];
        }
        try {
            $tag = $this->account($actor)->crew['tag'] ?? null;
        } catch (Throwable $exception) {
            $this->metrics->degraded('core', 'crew_tag', $exception);

            return null;
        }
        $session->put(self::TAG_SESSION, ['user' => $actor->userId, 'at' => $now, 'tag' => $tag]);

        return $tag;
    }

    public static function forgetTag(Session $session): void
    {
        $session->forget(self::TAG_SESSION);
    }

    public function saveInvites(Actor $actor, bool $enabled): CoreResponse
    {
        return $this->core->put('/account/crew', ['invites' => $enabled], $actor);
    }

    /** @param array{tag: string, name: string, description: string, join_policy: 'anyone'|'invite'} $fields */
    public function create(Actor $actor, array $fields): CoreResponse
    {
        return $this->core->post('/crews', ['crew_id' => (string) Str::uuid7()] + $fields, $actor);
    }

    /** @param array<string, string> $fields */
    public function update(Actor $actor, string $tag, array $fields): CoreResponse
    {
        return $this->core->patch('/crews/'.Ids::tag($tag), $fields, $actor);
    }

    public function delete(Actor $actor, string $tag): CoreResponse
    {
        return $this->core->delete('/crews/'.Ids::tag($tag), $actor);
    }

    /** @param array<string, mixed> $body */
    public function act(Actor $actor, string $tag, string $action, array $body = []): CoreResponse
    {
        $path = self::ACTIONS[$action] ?? throw new InvalidArgumentException('Unknown crew action.');

        return $this->core->post('/crews/'.Ids::tag($tag).'/'.$path, $body, $actor);
    }

    /** @param array<string, mixed> $body */
    public function invite(Actor $actor, string $tag, array $body): CoreResponse
    {
        return $this->core->post('/crews/'.Ids::tag($tag).'/invites', $body, $actor);
    }

    public function cancelInvite(Actor $actor, string $tag, string $username): CoreResponse
    {
        return $this->core->post('/crews/'.Ids::tag($tag).'/invites/'.Ids::username($username).'/cancel', [], $actor);
    }

    /** @param array<string, mixed> $body */
    public function decideRequest(Actor $actor, string $tag, string $username, bool $accept, array $body = []): CoreResponse
    {
        return $this->core->post('/crews/'.Ids::tag($tag).'/requests/'.Ids::username($username).'/'.($accept ? 'accept' : 'decline'), $body, $actor);
    }

    public function setRole(Actor $actor, string $tag, string $username, string $role): CoreResponse
    {
        if (! in_array($role, ['admin', 'member'], true)) {
            throw new InvalidArgumentException('Unknown crew role.');
        }

        return $this->core->post('/crews/'.Ids::tag($tag).'/members/'.Ids::username($username).'/role', ['role' => $role], $actor);
    }

    public function remove(Actor $actor, string $tag, string $username): CoreResponse
    {
        return $this->core->post('/crews/'.Ids::tag($tag).'/members/'.Ids::username($username).'/remove', [], $actor);
    }

    public function transfer(Actor $actor, string $tag, string $username): CoreResponse
    {
        return $this->core->post('/crews/'.Ids::tag($tag).'/transfer', ['username' => Ids::username($username)], $actor);
    }

    /** @return array{crew: Crew, owner: UserRef, admins: list<UserRef>, reports: int}|null */
    public function modCrew(Actor $actor, string $tag): ?array
    {
        $response = $this->core->get('/mod/crews/'.Ids::tag($tag), [], $actor);
        if ($response->status === 404) {
            return null;
        }
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $json = $response->json;
        Json::exact($json, ['crew', 'owner', 'admins', 'reports'], 'mod_crew');
        $admins = Json::list($json, 'admins');
        if (count($admins) > 5) {
            throw CoreUnavailable::malformed('admins');
        }
        $crew = Crew::fromArray(Json::object($json, 'crew'));
        if ($crew->tag !== $tag) {
            throw CoreUnavailable::malformed('tag');
        }

        return [
            'crew' => $crew,
            'owner' => UserRef::fromArray(Json::object($json, 'owner')),
            'admins' => array_map(static fn (mixed $admin): UserRef => UserRef::fromArray(Json::asObject($admin, 'admin')), $admins),
            'reports' => Json::int($json, 'reports', 0, 1_000_000),
        ];
    }

    /**
     * @param  'held'|'hidden'|'reported'|null  $status
     * @return Page<array{crew: Crew, reports: int|null}>
     */
    public function modList(Actor $actor, ?string $status, ?string $cursor): Page
    {
        if (! $actor->isStaff() || ($status !== null && ! in_array($status, self::MOD_STATUSES, true))) {
            throw new InvalidArgumentException('Unknown crew list.');
        }
        $query = Ids::page($cursor, self::MOD_PAGE);
        if ($status !== null) {
            $query['status'] = $status;
        }

        return $this->modPage($this->core->get('/mod/crews', $query, $actor), $status);
    }

    /** @return Page<array{crew: Crew, reports: int|null}> */
    public function modSearch(Actor $actor, string $prefix): Page
    {
        if (! $actor->isStaff() || preg_match(self::PREFIX, $prefix) !== 1) {
            throw new InvalidArgumentException('Invalid crew prefix.');
        }

        $page = $this->modPage($this->core->get('/mod/crews/search/'.$prefix, [], $actor), null);
        foreach ($page->items as $item) {
            if (! str_starts_with($item['crew']->tag, $prefix)) {
                throw CoreUnavailable::malformed('items');
            }
        }

        return $page;
    }

    /**
     * @param  'held'|'hidden'|'reported'|null  $status
     * @return Page<array{crew: Crew, reports: int|null}>
     */
    private function modPage(CoreResponse $response, ?string $status): Page
    {
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        Json::exact($response->json, ['items', 'next'], 'mod_crews');

        return Page::fromArray($response->json, static function (array $items) use ($status): array {
            if (count($items) > self::MOD_PAGE) {
                throw CoreUnavailable::malformed('items');
            }
            $out = [];
            foreach ($items as $item) {
                $data = Json::asObject($item, 'crew');
                $reports = null;
                if (array_key_exists('reports_open', $data)) {
                    $reports = Json::int($data, 'reports_open', 0, 1_000_000);
                    unset($data['reports_open']);
                }
                $crew = Crew::fromArray($data);
                if (($status === 'held' && $crew->textState === 'clear') || ($status === 'hidden' && $crew->state !== 'hidden') || ($status === 'reported' && $reports === 0)) {
                    throw CoreUnavailable::malformed('items');
                }
                $out[] = ['crew' => $crew, 'reports' => $reports];
            }

            return $out;
        });
    }

    public function moderate(Actor $actor, string $tag, string $action, string $reason): CoreResponse
    {
        if (! in_array($action, self::MOD_ACTIONS, true) || ! $actor->isStaff() || ($action === 'remove' && ! $actor->isAdmin())) {
            throw new InvalidArgumentException('Unknown crew moderation.');
        }

        return $this->core->post('/mod/crews/'.Ids::tag($tag).'/'.$action, ['reason' => Moderation::reason($reason)], $actor);
    }
}
