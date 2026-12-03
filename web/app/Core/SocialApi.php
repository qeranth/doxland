<?php

declare(strict_types=1);

namespace App\Core;

use App\Core\Data\Badge;
use App\Core\Data\Banner;
use App\Core\Data\BestWeek;
use App\Core\Data\Contest;
use App\Core\Data\ContestSummary;
use App\Core\Data\Discovered;
use App\Core\Data\DiscoverHome;
use App\Core\Data\Json;
use App\Core\Data\ModContest;
use App\Core\Data\Notification;
use App\Core\Data\NotificationPrefs;
use App\Core\Data\Page;
use App\Core\Data\PasteMeta;
use App\Core\Data\Peek;
use App\Core\Data\Person;
use App\Core\Data\Relation;
use App\Core\Data\SocialCodes;
use App\Core\Data\UserStats;
use App\Keyd\KeydUnavailable;
use App\Seal\EpochSeals;
use App\Seal\Purpose;
use App\Support\ValkeyHealth;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Contracts\Session\Session;
use InvalidArgumentException;
use JsonException;
use Throwable;

final readonly class SocialApi
{
    public const HOME_CACHE = 'discover-home';

    public const HOME_TTL = 5;

    public const PAGE = 30;

    public const UNREAD_SESSION = 'doxland.unread';

    public const UNREAD_TTL = 30;

    public function __construct(
        private CoreClient $core,
        private Cache $cache,
        private EpochSeals $seals,
        private ValkeyHealth $valkey,
        private CountsApi $counts,
    ) {}

    public function home(Actor $actor): DiscoverHome
    {
        $cached = $this->cached();
        if ($cached !== null) {
            try {
                return DiscoverHome::fromArray($cached);
            } catch (CoreUnavailable) {
                $this->forgetHome();
            }
        }
        $response = $this->core->get('/discover/home', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $home = DiscoverHome::fromArray($response->json);
        $this->remember($response->json);

        return $home;
    }

    /** @return Page<PasteMeta> */
    public function recent(Actor $actor, ?string $cursor, int $limit = self::PAGE): Page
    {
        return $this->pastePage('/discover/recent', $actor, $cursor, $limit);
    }

    /** @return Page<PasteMeta> */
    public function following(Actor $actor, ?string $cursor): Page
    {
        return $this->pastePage('/discover/following', $actor, $cursor, self::PAGE);
    }

    public function random(Actor $actor): ?string
    {
        return $this->target($this->core->get('/discover/random', [], $actor));
    }

    public function next(Actor $actor, string $pasteId): ?string
    {
        return $this->target($this->core->get('/pastes/'.self::pasteId($pasteId).'/next', [], $actor));
    }

    /** @return list<PasteMeta> */
    public function similar(Actor $actor, string $pasteId): array
    {
        $response = $this->core->get('/pastes/'.self::pasteId($pasteId).'/similar', [], $actor);
        if ($response->status === 404) {
            return [];
        }
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $items = Discovered::from($response->json, 'items', 5);
        foreach ($items as $item) {
            if ($item->id === $pasteId) {
                throw CoreUnavailable::malformed('similar');
            }
        }

        return $items;
    }

    public function peek(Actor $actor, string $pasteId): ?Peek
    {
        $response = $this->core->get('/pastes/'.self::pasteId($pasteId).'/peek', [], $actor);
        if ($response->status === 404) {
            return null;
        }
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $peek = Peek::fromArray($response->json);
        if ($peek->id !== $pasteId) {
            throw CoreUnavailable::malformed('peek');
        }

        return $peek;
    }

    public function best(Actor $actor, ?string $week): ?BestWeek
    {
        $response = $this->core->get('/best', $week === null ? [] : ['week' => self::week($week)], $actor);
        if ($response->status === 404) {
            return null;
        }
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return BestWeek::fromArray($response->json, $actor->isStaff());
    }

    public function react(Actor $actor, string $target, string $id, string $code, bool $on): CoreResponse
    {
        if (! in_array($code, SocialCodes::REACTIONS, true)) {
            throw new InvalidArgumentException('Unknown reaction.');
        }
        $path = match ($target) {
            'paste' => '/pastes/'.self::pasteId($id).'/reactions',
            'comment' => '/comments/'.self::uuid($id).'/reactions',
            default => throw new InvalidArgumentException('Unknown reaction target.'),
        };

        return $this->core->post($path, ['reaction' => $code, 'on' => $on], $actor);
    }

    public function follow(Actor $actor, string $userId, bool $on): CoreResponse
    {
        return $this->core->post('/users/'.self::uuid($userId).'/follow', ['on' => $on], $actor);
    }

    public function block(Actor $actor, string $userId, bool $on): CoreResponse
    {
        return $this->core->post('/users/'.self::uuid($userId).'/block', ['on' => $on], $actor);
    }

    /** @return Page<Person> */
    public function people(Actor $actor, string $userId, string $list, ?string $cursor): Page
    {
        if (! in_array($list, ['followers', 'following'], true)) {
            throw new InvalidArgumentException('Unknown list.');
        }
        $response = $this->core->get('/users/'.self::uuid($userId).'/'.$list, self::cursor($cursor, self::PAGE), $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return Page::fromArray($response->json, Person::listFrom(...));
    }

    /** @return Page<Person> */
    public function blocks(Actor $actor, ?string $cursor): Page
    {
        $response = $this->core->get('/me/blocks', self::cursor($cursor, self::PAGE), $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return Page::fromArray($response->json, Person::listFrom(...));
    }

    public function relation(Actor $actor, string $userId): Relation
    {
        $response = $this->core->get('/users/'.self::uuid($userId).'/relation', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return Relation::fromArray($response->json);
    }

    /** @return list<Badge> */
    public function badges(Actor $actor, string $userId): array
    {
        $response = $this->core->get('/users/'.self::uuid($userId).'/badges', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return Badge::listFrom(Json::list($response->json, 'items'));
    }

    /** @return array{stats: UserStats|null, badges: list<Badge>, banner: Banner|null} */
    public static function profileExtras(CoreResponse $response, string $userId): array
    {
        $json = $response->json;

        return [
            'stats' => array_key_exists('stats', $json) && $json['stats'] !== null ? UserStats::fromArray(Json::object($json, 'stats'), $userId) : null,
            'badges' => array_key_exists('badges', $json) ? Badge::listFrom(Json::list($json, 'badges'), Badge::PROFILE_MAX) : [],
            'banner' => array_key_exists('banner', $json) && $json['banner'] !== null ? Banner::fromArray(Json::object($json, 'banner')) : null,
        ];
    }

    public function setBanner(Actor $actor, string $userId, string $content): CoreResponse
    {
        return $this->core->post('/users/'.self::uuid($userId).'/banner', ['content' => $content], $actor);
    }

    public function deleteBanner(Actor $actor, string $userId): CoreResponse
    {
        return $this->core->post('/users/'.self::uuid($userId).'/banner/delete', [], $actor);
    }

    /** @return Page<Notification> */
    public function notifications(Actor $actor, ?string $cursor): Page
    {
        $response = $this->core->get('/notifications', self::cursor($cursor, self::PAGE), $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return Page::fromArray($response->json, Notification::listFrom(...));
    }

    public function recentUnread(Session $session, Actor $actor): int
    {
        $cached = $session->get(self::UNREAD_SESSION);
        $now = CarbonImmutable::now()->getTimestamp();
        if (is_array($cached) && ($cached['user'] ?? null) === $actor->userId && is_int($cached['at'] ?? null)
            && $cached['at'] <= $now && $now - $cached['at'] < self::UNREAD_TTL
            && is_int($cached['unread'] ?? null) && $cached['unread'] >= 0 && $cached['unread'] <= SocialCodes::MAX_COUNT) {
            return $cached['unread'];
        }

        return $this->counts->fetch($session, $actor)['notifications'];
    }

    public static function rememberedUnread(Session $session, Actor $actor): ?int
    {
        $cached = $session->get(self::UNREAD_SESSION);

        return is_array($cached) && ($cached['user'] ?? null) === $actor->userId && is_int($cached['unread'] ?? null) ? $cached['unread'] : null;
    }

    public static function forgetUnread(Session $session): void
    {
        $session->forget(self::UNREAD_SESSION);
    }

    public function markRead(Actor $actor, ?string $through): CoreResponse
    {
        return $this->core->post('/notifications/read', $through === null ? ['all' => true] : ['through' => self::uuid($through)], $actor);
    }

    public function prefs(Actor $actor): NotificationPrefs
    {
        $response = $this->core->get('/notifications/prefs', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return NotificationPrefs::fromArray($response->json);
    }

    /**
     * @param  list<string>  $site
     * @param  list<string>  $telegram
     */
    public function savePrefs(Actor $actor, array $site, array $telegram): CoreResponse
    {
        return $this->core->post('/notifications/prefs', [
            'site' => SocialCodes::subset($site, SocialCodes::SWITCHABLE_TYPES),
            'telegram' => SocialCodes::subset($telegram, SocialCodes::SWITCHABLE_TYPES),
        ], $actor);
    }

    public function contest(Actor $actor, ?string $week, ?string $seed): ?Contest
    {
        $query = $seed === null ? [] : ['seed' => self::seed($seed)];
        $response = $this->core->get($week === null ? '/contests/current' : '/contests/'.self::week($week), $query, $actor);
        if ($response->status === 404) {
            return null;
        }
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $contest = Contest::fromArray($response->json);
        if ($week !== null && $contest->week !== $week) {
            throw CoreUnavailable::malformed('week');
        }

        return $contest;
    }

    /** @return Page<ContestSummary> */
    public function contests(Actor $actor, ?string $cursor): Page
    {
        $response = $this->core->get('/contests', self::cursor($cursor, self::PAGE), $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return Page::fromArray($response->json, ContestSummary::listFrom(...));
    }

    public function enter(Actor $actor, string $week, string $pasteId): CoreResponse
    {
        return $this->core->post('/contests/'.self::week($week).'/entries', ['paste_id' => self::pasteId($pasteId)], $actor);
    }

    public function withdraw(Actor $actor, string $week): CoreResponse
    {
        return $this->core->post('/contests/'.self::week($week).'/entries/withdraw', [], $actor);
    }

    public function vote(Actor $actor, string $week, ?string $pasteId): CoreResponse
    {
        return $this->core->post('/contests/'.self::week($week).'/votes', ['paste_id' => $pasteId === null ? null : self::pasteId($pasteId)], $actor);
    }

    public function modContest(Actor $actor, string $week): ?ModContest
    {
        $response = $this->core->get('/mod/contests/'.self::week($week), [], $actor);
        if ($response->status === 404) {
            return null;
        }
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return ModContest::fromArray($response->json);
    }

    public function setTheme(Actor $actor, string $week, string $theme, string $reason): CoreResponse
    {
        return $this->core->post('/mod/contests/'.self::week($week).'/theme', ['theme' => $theme, 'reason' => $reason], $actor);
    }

    public function judgeEntry(Actor $actor, string $week, string $pasteId, bool $disqualify, string $reason): CoreResponse
    {
        return $this->core->post('/mod/contests/'.self::week($week).'/entries/'.self::pasteId($pasteId).'/'.($disqualify ? 'disqualify' : 'requalify'), ['reason' => $reason], $actor);
    }

    /** @param list<string> $ids */
    public function judgeVotes(Actor $actor, string $week, array $ids, string $action, string $reason): CoreResponse
    {
        if (! in_array($action, ['release', 'void'], true) || $ids === [] || count($ids) > 100) {
            throw new InvalidArgumentException('Invalid vote decision.');
        }

        return $this->core->post('/mod/contests/'.self::week($week).'/votes', ['ids' => array_map(self::uuid(...), $ids), 'action' => $action, 'reason' => $reason], $actor);
    }

    public function revokeBadge(Actor $actor, string $userId, string $badge, string $reason): CoreResponse
    {
        if (! in_array($badge, SocialCodes::BADGES, true)) {
            throw new InvalidArgumentException('Unknown badge.');
        }

        return $this->core->post('/mod/users/'.self::uuid($userId).'/badges/'.$badge.'/revoke', ['reason' => $reason], $actor);
    }

    public function forgetHome(): void
    {
        try {
            $this->cache->forget(self::HOME_CACHE);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);
        }
    }

    public static function week(string $week): string
    {
        if (preg_match(SocialCodes::WEEK, $week) !== 1) {
            throw new InvalidArgumentException('Invalid week.');
        }

        return $week;
    }

    /** @return Page<PasteMeta> */
    private function pastePage(string $path, Actor $actor, ?string $cursor, int $limit): Page
    {
        $response = $this->core->get($path, self::cursor($cursor, max(1, min(50, $limit))), $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return Page::fromArray($response->json, static fn (array $items): array => Discovered::list($items, 50));
    }

    private function target(CoreResponse $response): ?string
    {
        if ($response->status === 404) {
            return null;
        }
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return Json::string($response->json, 'id', Json::PASTE_ID);
    }

    /** @return array<string, mixed>|null */
    private function cached(): ?array
    {
        if (! $this->valkey->available()) {
            return null;
        }
        try {
            $raw = $this->cache->get(self::HOME_CACHE);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);

            return null;
        }
        $opened = $raw === null ? null : $this->seals->open(Purpose::Cache, self::HOME_CACHE, $raw);
        if ($opened === null) {
            return null;
        }
        try {
            $decoded = json_decode($opened, true, 64, JSON_THROW_ON_ERROR);
        } catch (JsonException) {
            return null;
        }
        if (! is_array($decoded) || array_is_list($decoded)) {
            return null;
        }
        $out = [];
        foreach ($decoded as $key => $value) {
            $out[(string) $key] = $value;
        }

        return $out;
    }

    /** @param array<string, mixed> $json */
    private function remember(array $json): void
    {
        if (! $this->valkey->available()) {
            return;
        }
        try {
            $sealed = $this->seals->seal(Purpose::Cache, self::HOME_CACHE, json_encode($json, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR));
        } catch (JsonException|KeydUnavailable) {
            return;
        }
        try {
            $this->cache->put(self::HOME_CACHE, $sealed, self::HOME_TTL);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);
        }
    }

    /** @return array<string, string|int> */
    private static function cursor(?string $cursor, int $limit): array
    {
        $query = ['limit' => $limit];
        if ($cursor !== null) {
            if (preg_match(Json::CURSOR, $cursor) !== 1) {
                throw CoreFailure::notFound();
            }
            $query['after'] = $cursor;
        }

        return $query;
    }

    private static function pasteId(string $id): string
    {
        if (preg_match(Json::PASTE_ID, $id) !== 1) {
            throw CoreFailure::notFound();
        }

        return $id;
    }

    private static function uuid(string $id): string
    {
        if (preg_match(Json::UUID, $id) !== 1) {
            throw CoreFailure::notFound();
        }

        return $id;
    }

    private static function seed(string $seed): string
    {
        if (preg_match('/\A[0-9a-f]{16}\z/', $seed) !== 1) {
            throw new InvalidArgumentException('Invalid seed.');
        }

        return $seed;
    }
}
