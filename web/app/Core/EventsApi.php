<?php

declare(strict_types=1);

namespace App\Core;

use App\Core\Data\Json;
use App\Seal\Tags;
use App\Support\Metrics;
use Throwable;

final readonly class EventsApi
{
    public const MAX_TOPICS = 16;

    public const MAX_PASTE_TOPICS = 8;

    public const MAX_DEVICE_TOPICS = 4;

    public const MAX_REVOKED = 64;

    public const TOPIC = '/\A(?:me|live|staff|paste:[0-9A-Za-z]{12}|device:[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})\z/';

    public const TOKEN = '/\Adxe_[A-Za-z0-9_-]{43}\z/';

    public function __construct(
        private CoreClient $core,
        private Tags $tags,
        private Metrics $metrics,
    ) {}

    public static function on(): bool
    {
        return config('doxland.events') === 'on';
    }

    /**
     * @param  list<string>  $topics
     * @return array{token: string, expires_at: string, topics: list<string>}|CoreResponse
     */
    public function mint(Actor $actor, ?string $sessionId, array $topics): array|CoreResponse
    {
        $response = $this->core->post('/events/tokens', [
            'topics' => $topics,
            'session_tag' => $sessionId === null ? null : $this->tags->sessionTag($sessionId),
        ], $actor);
        if ($response->status !== 201) {
            $this->metrics->increment('doxland_web_social_total', ['action' => 'event_token', 'result' => 'refused']);

            return $response;
        }
        $json = $response->json;
        $token = Json::string($json, 'token', self::TOKEN);
        $granted = [];
        foreach (Json::list($json, 'topics') as $topic) {
            if (! is_string($topic) || ! in_array($topic, $topics, true) || in_array($topic, $granted, true)) {
                throw CoreUnavailable::malformed('topics');
            }
            $granted[] = $topic;
        }
        $expires = Json::time($json, 'expires_at');
        if (! $expires->isFuture()) {
            throw CoreUnavailable::malformed('expires_at');
        }
        $this->metrics->increment('doxland_web_social_total', ['action' => 'event_token', 'result' => 'minted']);

        return ['token' => $token, 'expires_at' => $expires->utc()->format('Y-m-d\TH:i:s\Z'), 'topics' => $granted];
    }

    /** @param list<string> $sessionIds */
    public function revoke(array $sessionIds): void
    {
        if (! self::on()) {
            return;
        }
        foreach (array_slice(array_values(array_unique($sessionIds)), 0, self::MAX_REVOKED) as $sessionId) {
            try {
                $response = $this->core->post('/events/revoke', ['session_tag' => $this->tags->sessionTag($sessionId)], Actor::service('sessions'));
                $result = $response->ok() ? 'revoked' : 'refused';
            } catch (Throwable $exception) {
                $this->metrics->degraded('core', 'events_revoke', $exception);
                $result = 'failed';
            }
            $this->metrics->increment('doxland_web_social_total', ['action' => 'event_revoke', 'result' => $result]);
        }
    }
}
