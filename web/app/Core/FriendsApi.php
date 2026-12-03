<?php

declare(strict_types=1);

namespace App\Core;

use App\Core\Data\Friend;
use App\Core\Data\FriendSettings;
use App\Core\Data\Json;
use App\Core\Data\Page;
use App\Support\Metrics;
use App\Support\SessionCount;
use Illuminate\Contracts\Session\Session;
use InvalidArgumentException;
use Throwable;

final readonly class FriendsApi
{
    public const PAGE = 50;

    public const ACTIONS = ['request', 'cancel', 'accept', 'decline', 'remove'];

    public const REQUESTS_SESSION = 'doxland.friend_requests';

    public const REQUESTS_TTL = 30;

    public function __construct(
        private CoreClient $core,
        private Metrics $metrics,
    ) {}

    /** @return Page<Friend> */
    public function friends(Actor $actor, ?string $cursor): Page
    {
        return $this->page($actor, '/friends', $cursor, 'since_day');
    }

    /** @return Page<Friend> */
    public function crewInvitable(Actor $actor): Page
    {
        return $this->page($actor, '/friends', null, 'since_day', ['for' => 'crew']);
    }

    /** @return Page<Friend> */
    public function requests(Actor $actor, ?string $cursor): Page
    {
        return $this->page($actor, '/friends/requests', $cursor, 'created_day');
    }

    /** @return Page<Friend> */
    public function sent(Actor $actor, ?string $cursor): Page
    {
        return $this->page($actor, '/friends/sent', $cursor, 'created_day');
    }

    /** @return Page<Friend>|null */
    public function ofUser(Actor $actor, string $username, ?string $cursor): ?Page
    {
        $response = $this->core->get('/users/'.Ids::username($username).'/friends', Ids::page($cursor, self::PAGE), $actor);
        if ($response->status === 404) {
            return null;
        }

        return $this->toPage($response, 'since_day');
    }

    public function act(Actor $actor, string $username, string $action): CoreResponse
    {
        if (! $actor->isUser() || ! in_array($action, self::ACTIONS, true)) {
            throw new InvalidArgumentException('Unknown friend action.');
        }

        return $this->core->post('/friends/'.Ids::username($username).'/'.$action, [], $actor);
    }

    public function settings(Actor $actor): FriendSettings
    {
        $response = $this->core->get('/friends/settings', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return FriendSettings::fromArray($response->json);
    }

    public function saveSettings(Actor $actor, FriendSettings $settings): CoreResponse
    {
        if (! $actor->isUser()) {
            throw new InvalidArgumentException('Only accounts have friend settings.');
        }

        return $this->core->put('/friends/settings', $settings->toArray(), $actor);
    }

    public function pendingRequests(Session $session, Actor $actor): ?int
    {
        if (! $actor->isUser() || $actor->userId === null) {
            return null;
        }
        $cached = SessionCount::read($session, self::REQUESTS_SESSION, $actor->userId, self::REQUESTS_TTL, self::PAGE);
        if ($cached !== false) {
            return $cached;
        }
        try {
            $count = count($this->requests($actor, null)->items);
        } catch (Throwable $exception) {
            $this->metrics->degraded('core', 'friend_requests', $exception);
            $count = null;
        }
        self::rememberRequests($session, $actor, $count);

        return $count;
    }

    public static function rememberRequests(Session $session, Actor $actor, ?int $count): void
    {
        if (! $actor->isUser() || $actor->userId === null) {
            throw new InvalidArgumentException('Only accounts have friend requests.');
        }
        SessionCount::put($session, self::REQUESTS_SESSION, $actor->userId, $count, self::PAGE);
    }

    public static function forgetRequests(Session $session): void
    {
        $session->forget(self::REQUESTS_SESSION);
    }

    /**
     * @param  array<string, string>  $extra
     * @return Page<Friend>
     */
    private function page(Actor $actor, string $path, ?string $cursor, string $dayKey, array $extra = []): Page
    {
        if (! $actor->isUser()) {
            throw new InvalidArgumentException('Only accounts have friends.');
        }

        return $this->toPage($this->core->get($path, Ids::page($cursor, self::PAGE) + $extra, $actor), $dayKey);
    }

    /** @return Page<Friend> */
    private function toPage(CoreResponse $response, string $dayKey): Page
    {
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        Json::exact($response->json, ['items', 'next'], 'friends');

        return Page::fromArray($response->json, static fn (array $items): array => Friend::listFrom($items, $dayKey, self::PAGE));
    }
}
