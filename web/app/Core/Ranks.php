<?php

declare(strict_types=1);

namespace App\Core;

use App\Core\Data\AccountLimits;
use App\Core\Data\Json;
use App\Core\Data\Rank;
use App\Core\Data\RankTier;
use App\Support\BlockCache;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Session\Session;
use InvalidArgumentException;

final readonly class Ranks
{
    public const SESSION_KEY = 'doxland.limits';

    public const SESSION_TTL = 60;

    public const LOOKUP_MAX = 200;

    public function __construct(
        private CoreClient $core,
        private BlockCache $blocks,
    ) {}

    /**
     * @param  list<string>  $userIds
     * @return array<string, 'rich'|'elite'|null>
     */
    public function lookup(Actor $actor, array $userIds): array
    {
        $ids = array_values(array_unique($userIds));
        foreach ($ids as $id) {
            if (preg_match(Json::UUID, $id) !== 1) {
                throw new InvalidArgumentException('Invalid user id.');
            }
        }
        $ranks = [];
        foreach (array_chunk($ids, self::LOOKUP_MAX) as $chunk) {
            $response = $this->core->post('/ranks/lookup', ['user_ids' => $chunk], $actor);
            if (! $response->ok()) {
                throw CoreFailure::from($response);
            }
            $map = Json::object($response->json, 'ranks');
            foreach ($chunk as $id) {
                if (! array_key_exists($id, $map)) {
                    throw CoreUnavailable::malformed('ranks');
                }
                $ranks[$id] = Rank::display($map[$id]);
            }
        }

        return $ranks;
    }

    /** @return list<RankTier> */
    public function tiers(Actor $actor): array
    {
        return RankTier::listFrom($this->blocks->remember('ranks', 'tiers', function () use ($actor): array {
            $response = $this->core->get('/ranks/limits', [], $actor);
            if (! $response->ok()) {
                throw CoreFailure::from($response);
            }
            RankTier::listFrom($response->json);

            return $response->json;
        }));
    }

    public function guestTier(Actor $actor): RankTier
    {
        return $this->tiers($actor)[0];
    }

    public function accountLimits(Session $session, Actor $actor): AccountLimits
    {
        if (! $actor->isUser()) {
            throw new InvalidArgumentException('Account limits need a signed-in actor.');
        }
        $cached = $session->get(self::SESSION_KEY);
        $now = CarbonImmutable::now()->getTimestamp();
        if (is_array($cached) && ($cached['user'] ?? null) === $actor->userId && is_int($cached['at'] ?? null)
            && $cached['at'] <= $now && $now - $cached['at'] < self::SESSION_TTL && is_array($cached['data'] ?? null)) {
            try {
                return AccountLimits::fromArray($cached['data']);
            } catch (CoreUnavailable) {
                $session->forget(self::SESSION_KEY);
            }
        }
        $response = $this->core->get('/account/limits', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $limits = AccountLimits::fromArray($response->json);
        $session->put(self::SESSION_KEY, ['user' => $actor->userId, 'at' => $now, 'data' => $response->json]);

        return $limits;
    }

    public function tierFor(Session $session, Actor $actor): RankTier
    {
        return $actor->isUser() ? $this->accountLimits($session, $actor)->tier : $this->guestTier($actor);
    }

    public static function forget(Session $session): void
    {
        $session->forget(self::SESSION_KEY);
    }
}
