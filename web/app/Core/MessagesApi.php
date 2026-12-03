<?php

declare(strict_types=1);

namespace App\Core;

use App\Core\Data\Conversation;
use App\Core\Data\ConversationWith;
use App\Core\Data\DmIdentity;
use App\Core\Data\Json;
use App\Core\Data\Page;
use App\Support\Metrics;
use App\Support\SessionCount;
use Illuminate\Contracts\Session\Session;
use InvalidArgumentException;
use Throwable;

final readonly class MessagesApi
{
    public const PAGE = 30;

    public const WHO = ['everyone', 'following', 'friends', 'nobody'];

    public const ACTIONS = ['accept', 'decline', 'mute', 'unmute', 'hide'];

    public const UNREAD_SESSION = 'doxland.dm_unread';

    public const UNREAD_TTL = 30;

    public const MAX_BODY_BYTES = 327_680;

    private const NAME = '[a-z0-9_]{3,24}';

    private const UUID = '[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}';

    private const TAG = '[a-z][a-z0-9]{1,4}';

    private const LISTS = '#\A(conversations|requests)/after/([A-Za-z0-9_-]{16,120})\z#';

    private const CREW_LOG_AFTER = '#\Acrews/([a-z][a-z0-9]{1,4})/log/after/(0|[1-9][0-9]{0,4})\z#';

    private const GID = '[A-Za-z0-9_-]{21}[AQgw]';

    private const GROUP_AFTER = '#\Agroups/([A-Za-z0-9_-]{21}[AQgw])/(log|epochs)/after/(0|[1-9][0-9]{0,17})\z#';

    private const GROUP_MESSAGES_AFTER = '#\Agroups/([A-Za-z0-9_-]{21}[AQgw])/messages/([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})/after/(0|[1-9][0-9]{0,17})\z#';

    private const SEQ = '(?:0|[1-9][0-9]{0,17})';

    public const TOP_LEVEL = ['crews/', 'groups/', 'groups', 'friends/'];

    public const ROUTES = [
        ['GET', 'identity'],
        ['POST', 'identity'],
        ['DELETE', 'identity'],
        ['GET', 'users/'.self::NAME.'/identity'],
        ['PUT', 'roster'],
        ['POST', 'devices'],
        ['POST', 'devices/'.self::UUID.'/keys'],
        ['POST', 'devices/'.self::UUID.'/fallback'],
        ['DELETE', 'devices/'.self::UUID],
        ['GET', 'users/'.self::NAME.'/devices/'.self::UUID.'/bundle'],
        ['GET', 'conversations'],
        ['GET', 'requests'],
        ['GET', '(?:conversations|requests)/after/[A-Za-z0-9_-]{16,120}'],
        ['POST', 'conversations/'.self::UUID.'/(?:accept|decline|mute|unmute|hide)'],
        ['POST', 'send'],
        ['GET', 'pending/'.self::UUID],
        ['POST', 'pending/'.self::UUID.'/ack'],
        ['GET', 'unread'],
        ['GET', 'settings'],
        ['PUT', 'settings'],
        ['GET', 'with/'.self::NAME],
        ['POST', 'with/'.self::NAME.'/wait'],
        ['POST', 'crews/'.self::TAG.'/(?:log|epochs|grants)'],
        ['GET', 'crews/'.self::TAG.'/(?:grants/mine|keys/mine|log|epochs|identities)'],
        ['GET', 'crews/'.self::TAG.'/log/after/(?:0|[1-9][0-9]{0,4})'],
        ['PUT', 'crews/'.self::TAG.'/keys/mine'],
        ['GET', 'crews/'.self::TAG.'/chat'],
        ['POST', 'bundles'],
        ['GET', 'friends/'.self::NAME.'/identity'],
        ['POST', 'groups'],
        ['POST', 'groups/reserve'],
        ['GET', 'groups/unread'],
        ['GET', 'groups/copies/'.self::UUID],
        ['POST', 'groups/copies/'.self::UUID.'/ack'],
        ['POST', 'groups/invites/'.self::GID.'/(?:join|decline)'],
        ['GET', 'groups/'.self::GID],
        ['GET', 'groups/'.self::GID.'/(?:identities|lacking|log|epochs|state)'],
        ['GET', 'groups/'.self::GID.'/(?:log|epochs)/after/'.self::SEQ],
        ['GET', 'groups/'.self::GID.'/messages/'.self::UUID],
        ['GET', 'groups/'.self::GID.'/messages/'.self::UUID.'/after/'.self::SEQ],
        ['POST', 'groups/'.self::GID.'/(?:log|epochs|messages)'],
        ['PUT', 'groups/'.self::GID.'/(?:state|cursor)'],
        ['POST', 'groups/'.self::GID.'/invites/'.self::NAME.'/cancel'],
    ];

    public const SECRET_ROUTES = [['GET', 'identity'], ['POST', 'identity']];

    public function __construct(
        private CoreClient $core,
        private Metrics $metrics,
        private CountsApi $counts,
    ) {}

    public static function allowed(string $method, string $path): bool
    {
        foreach (self::ROUTES as [$allowedMethod, $pattern]) {
            if ($allowedMethod === $method && preg_match('#\A'.$pattern.'\z#', $path) === 1) {
                return true;
            }
        }

        return false;
    }

    public static function secret(string $method, string $path): bool
    {
        return in_array([$method, $path], self::SECRET_ROUTES, true);
    }

    /** @param array<string, mixed> $body */
    public function proxy(string $method, string $path, array $body, Actor $actor): CoreResponse
    {
        if (! $actor->isUser() || ! self::allowed($method, $path)) {
            throw new InvalidArgumentException('Not a message route.');
        }
        if ($method === 'GET' && preg_match(self::LISTS, $path, $match) === 1) {
            return $this->core->get('/dm/'.$match[1], ['after' => $match[2]], $actor);
        }
        if ($method === 'GET' && preg_match(self::CREW_LOG_AFTER, $path, $match) === 1) {
            return $this->core->get('/crews/'.$match[1].'/log', ['after' => $match[2]], $actor);
        }
        if ($method === 'GET' && preg_match(self::GROUP_AFTER, $path, $match) === 1) {
            return $this->core->get('/groups/'.$match[1].'/'.$match[2], ['after' => $match[3]], $actor);
        }
        if ($method === 'GET' && preg_match(self::GROUP_MESSAGES_AFTER, $path, $match) === 1) {
            return $this->core->get('/groups/'.$match[1].'/messages/'.$match[2], ['after' => $match[3]], $actor);
        }
        $target = self::target($path);
        if ($method === 'GET') {
            return $this->core->get($target, [], $actor);
        }

        return $this->core->call($method, $target, $body, $actor);
    }

    public static function target(string $path): string
    {
        foreach (self::TOP_LEVEL as $prefix) {
            if ($path === $prefix || str_starts_with($path, $prefix)) {
                return '/'.$path;
            }
        }

        return '/dm/'.$path;
    }

    public static function proxyName(string $path): string
    {
        return match (true) {
            str_starts_with($path, 'crews/') => 'crew_keys',
            $path === 'groups' || str_starts_with($path, 'groups/') => 'groups',
            str_starts_with($path, 'friends/') => 'friends',
            default => 'dm',
        };
    }

    /** @param array{conv: string, reason: string, note: string, items: list<array<string, mixed>>} $report */
    public function report(Actor $actor, array $report): CoreResponse
    {
        if (! $actor->isUser()) {
            throw new InvalidArgumentException('Only accounts report messages.');
        }

        return $this->core->post('/dm/reports', ['conv' => Ids::uuid($report['conv'])] + $report, $actor);
    }

    public function liveToken(Actor $actor, string $device): CoreResponse
    {
        return $this->core->post('/dm/live-token', ['device' => Ids::uuid($device)], $actor);
    }

    /** @return Page<Conversation> */
    public function conversations(Actor $actor, ?string $cursor, bool $requests): Page
    {
        $response = $this->core->get($requests ? '/dm/requests' : '/dm/conversations', Ids::page($cursor, self::PAGE), $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $page = Page::fromArray($response->json, Conversation::listFrom(...));
        foreach ($page->items as $conversation) {
            if (($conversation->state === 'request') !== $requests) {
                throw CoreUnavailable::malformed('conversation');
            }
        }

        return $page;
    }

    public function with(Actor $actor, string $username): ?ConversationWith
    {
        $response = $this->core->get('/dm/with/'.Ids::username($username), [], $actor);
        if ($response->status === 404 || ($response->status === 403 && $response->errorCode() === 'dm_not_allowed')) {
            return null;
        }
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return ConversationWith::fromArray($response->json, $username);
    }

    /** @return array{conversations: int, requests: int} */
    public function unread(Actor $actor): array
    {
        $response = $this->core->get('/dm/unread', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        Json::exact($response->json, ['conversations', 'requests'], 'unread');

        return [
            'conversations' => Json::int($response->json, 'conversations', 0, Conversation::MAX_UNREAD),
            'requests' => Json::int($response->json, 'requests', 0, Conversation::MAX_UNREAD),
        ];
    }

    public function recentUnread(Session $session, Actor $actor): ?int
    {
        if (! $actor->isUser() || $actor->userId === null || config('doxland.messages') !== 'on') {
            return null;
        }
        $cached = SessionCount::read($session, self::UNREAD_SESSION, $actor->userId, self::UNREAD_TTL, Conversation::MAX_UNREAD);
        if ($cached !== false) {
            return $cached;
        }
        try {
            return $this->counts->fetch($session, $actor)['messages'];
        } catch (Throwable $exception) {
            $this->metrics->degraded('core', 'dm_unread', $exception);
            SessionCount::put($session, self::UNREAD_SESSION, $actor->userId, null, Conversation::MAX_UNREAD);

            return null;
        }
    }

    public static function forgetUnread(Session $session): void
    {
        $session->forget(self::UNREAD_SESSION);
    }

    public function act(Actor $actor, string $conv, string $action): CoreResponse
    {
        if (! in_array($action, self::ACTIONS, true)) {
            throw new InvalidArgumentException('Unknown conversation action.');
        }

        return $this->core->post('/dm/conversations/'.Ids::uuid($conv).'/'.$action, [], $actor);
    }

    /** @return 'everyone'|'following'|'friends'|'nobody' */
    public function settings(Actor $actor): string
    {
        $response = $this->core->get('/dm/settings', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        Json::exact($response->json, ['who'], 'dm_settings');

        return Json::enum($response->json, 'who', self::WHO);
    }

    public function saveSettings(Actor $actor, string $who): CoreResponse
    {
        if (! in_array($who, self::WHO, true)) {
            throw new InvalidArgumentException('Unknown message setting.');
        }

        return $this->core->put('/dm/settings', ['who' => $who], $actor);
    }

    public function identity(Actor $actor): ?DmIdentity
    {
        $response = $this->core->get('/dm/identity', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $raw = $response->json['identity'] ?? null;
        if (! array_key_exists('identity', $response->json) || ($raw !== null && ! is_array($raw))) {
            throw CoreUnavailable::malformed('identity');
        }
        if ($raw === null) {
            return null;
        }
        $identity = Json::object($response->json, 'identity');

        return DmIdentity::fromArray($identity);
    }

    public function removeDevice(Actor $actor, string $device): CoreResponse
    {
        return $this->core->delete('/dm/devices/'.Ids::uuid($device), $actor);
    }
}
