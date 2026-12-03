<?php

declare(strict_types=1);

namespace App\Core;

use App\Core\Admin\Moderation;
use App\Core\Data\Json;
use App\Core\Data\LiveEvent;
use App\Core\Data\Page;
use App\Core\Data\PasteMeta;
use App\Core\Data\Pick;
use App\Support\BlockCache;
use InvalidArgumentException;

final readonly class DiscoveryApi
{
    public const LIVE_PAGE = 50;

    public const DAYS_PAGE = 30;

    public const CANDIDATES = 5;

    public function __construct(
        private CoreClient $core,
        private BlockCache $blocks,
    ) {}

    /** @return array{items: list<LiveEvent>, seq: int, next: string|null} */
    public function live(Actor $actor, ?string $cursor): array
    {
        return $this->events($this->core->get('/live', Ids::page($cursor, self::LIVE_PAGE), $actor));
    }

    /** @return array{items: list<LiveEvent>, seq: int, next: string|null} */
    public function liveAfter(Actor $actor, int $seq): array
    {
        if ($seq < 0) {
            throw CoreFailure::notFound();
        }
        $events = $this->events($this->core->get('/live', ['after_seq' => $seq, 'limit' => self::LIVE_PAGE], $actor));
        foreach ($events['items'] as $event) {
            if ($event->seq <= $seq) {
                throw CoreUnavailable::malformed('live_event');
            }
        }

        return $events;
    }

    public function today(Actor $actor, ?string $day): ?Pick
    {
        $json = $day === null
            ? $this->blocks->remember('today', self::localeKey(app()->getLocale()), fn (): array => $this->todayJson($actor, null))
            : $this->todayJson($actor, self::day($day));
        Json::exact($json, ['pick'], 'today');
        if ($json['pick'] === null) {
            return null;
        }
        $pick = Pick::fromArray(Json::object($json, 'pick'));
        if ($day !== null && $pick->day !== $day) {
            throw CoreUnavailable::malformed('day');
        }

        return $pick;
    }

    public function forgetToday(): void
    {
        foreach (array_keys(config()->array('doxland.locales')) as $locale) {
            $this->blocks->forget('today', self::localeKey((string) $locale));
        }
    }

    public static function localeKey(string $locale): string
    {
        $key = mb_strtolower($locale);

        return preg_match('/\A[a-z]{2,3}(?:-[a-z]{2})?\z/', $key) === 1 ? $key : 'en';
    }

    /** @return array<string, mixed> */
    private function todayJson(Actor $actor, ?string $day): array
    {
        $response = $this->core->get($day === null ? '/today' : '/today/'.$day, [], $actor);
        if ($response->status === 404 && $day !== null) {
            throw CoreFailure::notFound();
        }
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }

        return $response->json;
    }

    /** @return Page<Pick> */
    public function days(Actor $actor, ?string $cursor): Page
    {
        $response = $this->core->get('/days', Ids::page($cursor, self::DAYS_PAGE), $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $page = Page::fromArray($response->json, static fn (array $items): array => Pick::listFrom($items, self::DAYS_PAGE));
        for ($i = 1, $n = count($page->items); $i < $n; $i++) {
            if (strcmp($page->items[$i]->day, $page->items[$i - 1]->day) >= 0) {
                throw CoreUnavailable::malformed('items');
            }
        }

        return $page;
    }

    /** @return array{day: string, pick: Pick|null, candidates: list<array{paste: PasteMeta, score: float}>} */
    public function modToday(Actor $actor): array
    {
        $response = $this->core->get('/mod/today', [], $actor);
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $json = $response->json;
        Json::exact($json, ['day', 'pick', 'candidates'], 'mod_today');
        $day = Pick::day(Json::string($json, 'day', Pick::DAY));
        $pick = $json['pick'] === null ? null : Pick::fromArray(Json::object($json, 'pick'));
        $raw = Json::list($json, 'candidates');
        if (count($raw) > self::CANDIDATES || ($pick !== null && $pick->day !== $day)) {
            throw CoreUnavailable::malformed('mod_today');
        }
        $candidates = [];
        foreach ($raw as $entry) {
            $candidate = Json::asObject($entry, 'candidate');
            Json::exact($candidate, ['paste', 'score'], 'candidate');
            $score = $candidate['score'];
            if (! (is_int($score) || is_float($score)) || ! is_finite((float) $score) || $score < 0) {
                throw CoreUnavailable::malformed('score');
            }
            $candidates[] = ['paste' => PasteMeta::fromArray(Json::object($candidate, 'paste')), 'score' => (float) $score];
        }

        return ['day' => $day, 'pick' => $pick, 'candidates' => $candidates];
    }

    public function veto(Actor $actor, string $reason): CoreResponse
    {
        if (! $actor->isStaff()) {
            throw new InvalidArgumentException('Only staff veto a pick.');
        }

        return $this->core->post('/mod/today/veto', ['reason' => Moderation::reason($reason)], $actor);
    }

    public static function day(string $day): string
    {
        if (preg_match(Pick::DAY, $day) !== 1) {
            throw CoreFailure::notFound();
        }
        try {
            return Pick::day($day);
        } catch (CoreUnavailable) {
            throw CoreFailure::notFound();
        }
    }

    /** @return array{items: list<LiveEvent>, seq: int, next: string|null} */
    private function events(CoreResponse $response): array
    {
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $json = $response->json;
        Json::exact($json, ['items', 'seq', 'next'], 'live');
        $items = LiveEvent::listFrom(Json::list($json, 'items'), self::LIVE_PAGE);
        $seq = Json::int($json, 'seq', 0);
        if ($items !== [] && $items[0]->seq > $seq) {
            throw CoreUnavailable::malformed('seq');
        }

        return ['items' => $items, 'seq' => $seq, 'next' => Json::nullableString($json, 'next', Json::CURSOR)];
    }
}
