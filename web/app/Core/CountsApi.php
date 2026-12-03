<?php

declare(strict_types=1);

namespace App\Core;

use App\Core\Data\Conversation;
use App\Core\Data\Json;
use App\Core\Data\SocialCodes;
use App\Support\SessionCount;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Session\Session;
use InvalidArgumentException;

final readonly class CountsApi
{
    public const MAX_REQUESTS = 999;

    public const BOUND = 1_000_000;

    public function __construct(private CoreClient $core) {}

    /** @return array{notifications: int, messages: int|null, groups: int|null, friend_requests: int, crew_requests: int} */
    public function fetch(Session $session, Actor $actor): array
    {
        if (! $actor->isUser() || $actor->userId === null) {
            throw new InvalidArgumentException('Counts belong to a signed-in account.');
        }
        $response = $this->core->get('/me/counts', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $json = $response->json;
        $counts = [
            'notifications' => min(SocialCodes::MAX_COUNT, Json::int($json, 'notifications', 0, self::BOUND)),
            'messages' => self::nullable($json, 'messages', Conversation::MAX_UNREAD),
            'groups' => self::nullable($json, 'groups', GroupsApi::MAX_UNREAD),
            'friend_requests' => min(self::MAX_REQUESTS, Json::int($json, 'friend_requests', 0, self::BOUND)),
            'crew_requests' => min(self::MAX_REQUESTS, Json::int($json, 'crew_requests', 0, self::BOUND)),
        ];
        $session->put(SocialApi::UNREAD_SESSION, ['user' => $actor->userId, 'at' => CarbonImmutable::now()->getTimestamp(), 'unread' => $counts['notifications']]);
        if (config('doxland.messages') === 'on') {
            SessionCount::put($session, MessagesApi::UNREAD_SESSION, $actor->userId, $counts['messages'], Conversation::MAX_UNREAD);
            SessionCount::put($session, GroupsApi::UNREAD_SESSION, $actor->userId, $counts['groups'], GroupsApi::MAX_UNREAD);
        }

        return $counts;
    }

    /** @param array<string, mixed> $json */
    private static function nullable(array $json, string $key, int $max): ?int
    {
        if (! array_key_exists($key, $json)) {
            throw CoreUnavailable::malformed($key);
        }

        return $json[$key] === null ? null : min($max, Json::int($json, $key, 0, self::BOUND));
    }
}
