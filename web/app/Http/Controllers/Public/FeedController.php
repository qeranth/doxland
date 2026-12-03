<?php

declare(strict_types=1);

namespace App\Http\Controllers\Public;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreFailure;
use App\Core\CoreUnavailable;
use App\Core\Data\CollectionPage;
use App\Core\Data\Intel\Kind;
use App\Core\Data\Page;
use App\Core\Data\PasteMeta;
use App\Core\Languages;
use App\Http\Controllers\Controller;
use App\Keyd\KeydUnavailable;
use App\Models\User;
use App\Seal\EpochSeals;
use App\Seal\Purpose;
use App\Support\Feed\AtomFeed;
use App\Support\Feed\FeedEntry;
use App\Support\Http\Conditional;
use App\Support\I18n\Locales;
use App\Support\Metrics;
use App\Support\SiteUrl;
use App\Support\ValkeyHealth;
use App\View\Format;
use App\View\Text;
use Carbon\CarbonImmutable;
use Closure;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Http\Request;
use Illuminate\Http\Response;
use Illuminate\Support\Facades\Log;
use JsonException;
use Throwable;

final class FeedController extends Controller
{
    public const ENTRIES = 50;

    public const COLLECTION_ENTRIES = 100;

    public const CACHE_TTL = 60;

    public const MAX_AGE = 300;

    public const TAG_PREFIX = 'doxland-feed-v1|';

    public function __construct(
        private readonly CoreClient $core,
        private readonly Languages $languages,
        private readonly Locales $locales,
        private readonly Cache $cache,
        private readonly ValkeyHealth $valkey,
        private readonly Metrics $metrics,
        private readonly EpochSeals $seals,
    ) {}

    public function recent(Request $request): Response
    {
        return $this->serve($request, 'recent', function (Actor $actor): array {
            $response = $this->core->get('/archive', ['limit' => self::ENTRIES], $actor);
            if (! $response->ok()) {
                throw CoreFailure::from($response);
            }
            $feed = $this->feed('feed/recent', Text::get('common.feeds.recent.title'), Text::get('common.feeds.recent.subtitle'), '/feed/recent.atom', '/archive', null);
            $this->entries($feed, self::listable(Page::fromArray($response->json, PasteMeta::listFrom(...))->items), $actor);

            return ['feed' => $feed, 'private' => false];
        });
    }

    public function user(Request $request, string $username): Response
    {
        return $this->serve($request, 'user', function (Actor $actor) use ($username): ?array {
            $user = User::query()->where('username', $username)->first();
            if (! $user instanceof User) {
                return null;
            }
            $response = $this->core->get('/users/'.$user->id.'/pastes', ['limit' => self::ENTRIES], $actor);
            if ($response->status === 404) {
                return null;
            }
            if (! $response->ok()) {
                throw CoreFailure::from($response);
            }
            $pastes = array_filter(
                self::listable(Page::fromArray($response->json, PasteMeta::listFrom(...))->items),
                static fn (PasteMeta $paste): bool => $paste->ownerId === $user->id,
            );
            $feed = $this->feed(
                'feed/user/'.$user->username,
                Text::get('common.feeds.user.title', ['username' => $user->username]),
                Text::get('common.feeds.user.subtitle', ['username' => $user->username]),
                '/u/'.$user->username.'/feed.atom',
                '/u/'.$user->username,
                null,
            );
            $this->entries($feed, array_values($pastes), $actor);

            return ['feed' => $feed, 'private' => false];
        });
    }

    public function collection(Request $request, string $id): Response
    {
        return $this->serve($request, 'collection', function (Actor $actor) use ($id): ?array {
            $first = $this->collectionPage($id, 1, $actor);
            if ($first === null || $first->collection->visibility === 'private' || $first->collection->isHidden()) {
                return null;
            }
            $items = $first->items;
            if ($first->pages > 1) {
                $second = $this->collectionPage($id, 2, $actor);
                $items = [...$items, ...($second === null ? [] : $second->items)];
            }
            $collection = $first->collection;
            $unlisted = $collection->visibility === 'unlisted';
            $pastes = [];
            foreach ($items as $item) {
                $paste = $item->paste;
                if ($paste === null || $paste->status !== 'active' || $paste->consumed) {
                    continue;
                }
                $visible = $paste->isListable() || ($unlisted && $paste->visibility === 'unlisted' && $paste->ownerId === $collection->ownerId);
                if ($visible && count($pastes) < self::COLLECTION_ENTRIES) {
                    $pastes[] = $paste;
                }
            }
            $feed = $this->feed(
                'feed/collection/'.$collection->id,
                Text::get('common.feeds.collection.title', ['title' => $collection->title]),
                Text::get('common.feeds.collection.subtitle', ['username' => $collection->ownerName]),
                '/c/'.$collection->id.'/feed.atom',
                '/c/'.$collection->id,
                $collection->updatedAt,
            );
            $this->entries($feed, $pastes, $actor);

            return ['feed' => $feed, 'private' => $unlisted];
        });
    }

    /**
     * @param  list<PasteMeta>  $pastes
     * @return list<PasteMeta>
     */
    public static function listable(array $pastes): array
    {
        return array_values(array_filter($pastes, static fn (PasteMeta $paste): bool => $paste->isListable()));
    }

    public static function cacheKey(string $feed, string $path, string $locale, string $origin): string
    {
        return 'feed:v1:'.hash('sha256', $feed.'|'.$path.'|'.$locale.'|'.$origin);
    }

    public static function etag(string $body): string
    {
        return rtrim(strtr(base64_encode(mb_substr(hash('sha256', self::TAG_PREFIX.$body, true), 0, 16, '8bit')), '+/', '-_'), '=');
    }

    /** @param Closure(Actor): (array{feed: AtomFeed, private: bool}|null) $build */
    private function serve(Request $request, string $name, Closure $build): Response
    {
        $ip = $request->ip();
        if (! is_string($ip)) {
            return $this->missing($name);
        }
        $locale = app()->getLocale();
        $key = self::cacheKey($name, $request->getPathInfo(), $locale, $request->getSchemeAndHttpHost());
        $entry = $this->cached($key);
        if ($entry === null) {
            try {
                $built = $build(Actor::anonymous($ip));
            } catch (CoreFailure $failure) {
                $status = $failure->getStatusCode();
                if ($status === 404 || $status === 410 || $status === 403) {
                    return $this->missing($name);
                }

                return $this->unavailable($name, $status === 429 ? ($failure->retryAfter ?? 60) : CoreUnavailable::DEFAULT_RETRY_AFTER, $status === 429 ? 429 : 503);
            } catch (CoreUnavailable $exception) {
                return $this->unavailable($name, $exception->retryAfter, 503);
            }
            if ($built === null) {
                return $this->missing($name);
            }
            try {
                $body = $built['feed']->render();
            } catch (Throwable $exception) {
                Log::error('feed render failed', ['event' => 'feed_render_failed', 'feed' => $name, 'error_kind' => $exception::class]);
                $this->metrics->degraded('view', 'feed_render', $exception);

                return $this->unavailable($name, CoreUnavailable::DEFAULT_RETRY_AFTER, 503);
            }
            $entry = ['body' => $body, 'etag' => self::etag($body), 'updated' => $built['feed']->updated()->getTimestamp(), 'private' => $built['private']];
            $this->store($key, $entry);
        }
        $updated = CarbonImmutable::createFromTimestampUTC($entry['updated']);
        $headers = [
            'Content-Type' => 'application/atom+xml; charset=utf-8',
            'Cache-Control' => ($entry['private'] ? 'private' : 'public').', max-age='.self::MAX_AGE,
            'ETag' => Conditional::quote($entry['etag']),
            'Last-Modified' => Conditional::httpDate($updated),
            'Content-Language' => $this->locales->get($locale)->lang,
        ];
        if ($entry['private']) {
            $headers['X-Robots-Tag'] = 'noindex';
        }
        $ifNoneMatch = $request->headers->get('If-None-Match');
        $notModified = $ifNoneMatch !== null && Conditional::entityTags($ifNoneMatch) !== null
            ? Conditional::noneMatch($ifNoneMatch, $entry['etag'])
            : Conditional::notModifiedSince($request->headers->get('If-Modified-Since'), $updated);
        $this->metrics->increment('doxland_web_feed_total', ['feed' => $name, 'status' => $notModified ? '304' : '200']);
        if ($notModified) {
            return response('', 304, $headers);
        }

        return response($entry['body'], 200, $headers);
    }

    private function collectionPage(string $id, int $page, Actor $actor): ?CollectionPage
    {
        $response = $this->core->get('/collections/'.$id, ['page' => $page], $actor);
        if ($response->status === 404 || $response->status === 400) {
            return null;
        }
        if (! $response->ok()) {
            throw CoreFailure::from($response);
        }
        $parsed = CollectionPage::fromArray($response->json, $page);

        return $parsed->collection->id === $id ? $parsed : null;
    }

    private function feed(string $tag, string $title, string $subtitle, string $self, string $alternate, ?CarbonImmutable $floor): AtomFeed
    {
        return new AtomFeed(
            'tag:'.SiteUrl::host().',2026:'.$tag,
            $this->locales->get(app()->getLocale())->lang,
            $title,
            $subtitle,
            SiteUrl::to($self),
            SiteUrl::to($alternate),
            SiteUrl::to('/archive/kind'),
            $floor,
        );
    }

    /** @param list<PasteMeta> $pastes */
    private function entries(AtomFeed $feed, array $pastes, Actor $actor): void
    {
        $host = SiteUrl::host();
        foreach ($pastes as $paste) {
            try {
                $syntax = $this->languages->name($paste->syntax, $actor);
            } catch (CoreUnavailable) {
                $syntax = $paste->syntax;
            }
            $marks = [];
            if ($paste->encrypted) {
                $marks[] = Text::get('common.feeds.marks.encrypted');
            }
            if ($paste->hasPassword) {
                $marks[] = Text::get('common.feeds.marks.password');
            }
            $kind = $paste->kind;
            $kindLabel = $kind === null ? null : Text::get('public.kinds.'.$kind->value);
            $summary = Text::get($kind === null ? 'common.feeds.summary' : 'common.feeds.kind', [
                'syntax' => $syntax,
                'kind' => $kind === Kind::Code ? $syntax : (string) $kindLabel,
                'size' => Format::size($paste->sizeBytes),
                'lines' => trans_choice('common.feeds.lines', $paste->lineCount, ['count' => Format::number($paste->lineCount)]),
            ]);
            $feed->add(new FeedEntry(
                id: 'tag:'.$host.',2026:paste/'.$paste->id,
                title: trim($paste->title) === '' ? Text::get('common.feeds.untitled') : Format::cleanTitle($paste->title),
                url: SiteUrl::paste($paste->id),
                published: $paste->createdAt,
                updated: $paste->lastModified(),
                author: $paste->ownerName ?? Text::get('common.feeds.anonymous'),
                authorUrl: $paste->ownerName === null ? null : SiteUrl::to('/u/'.$paste->ownerName),
                category: $paste->syntax,
                categoryLabel: $syntax,
                summary: $marks === [] ? $summary : $summary.' '.implode(' ', $marks),
                kind: $kind?->value,
                kindLabel: $kindLabel,
            ));
        }
    }

    /** @return array{body: string, etag: string, updated: int, private: bool}|null */
    private function cached(string $key): ?array
    {
        if (! $this->valkey->available()) {
            return null;
        }
        try {
            $raw = $this->cache->get($key);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);

            return null;
        }
        $opened = $raw === null ? null : $this->seals->open(Purpose::Cache, $key, $raw);
        if ($opened === null) {
            return null;
        }
        try {
            $value = json_decode($opened, true, 8, JSON_THROW_ON_ERROR);
        } catch (JsonException) {
            return null;
        }
        if (! is_array($value) || ($value['v'] ?? null) !== 1) {
            return null;
        }
        $body = $value['body'] ?? null;
        $etag = $value['etag'] ?? null;
        $updated = $value['updated'] ?? null;
        $private = $value['private'] ?? null;
        if (! is_string($body) || ! is_string($etag) || $etag !== self::etag($body) || ! is_int($updated) || ! is_bool($private)) {
            return null;
        }

        return ['body' => $body, 'etag' => $etag, 'updated' => $updated, 'private' => $private];
    }

    /** @param array{body: string, etag: string, updated: int, private: bool} $entry */
    private function store(string $key, array $entry): void
    {
        if (! $this->valkey->available()) {
            return;
        }
        try {
            $sealed = $this->seals->seal(Purpose::Cache, $key, json_encode(['v' => 1] + $entry, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR));
        } catch (JsonException|KeydUnavailable) {
            return;
        }
        try {
            $this->cache->put($key, $sealed, self::CACHE_TTL);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);
        }
    }

    private function missing(string $name): Response
    {
        $this->metrics->increment('doxland_web_feed_total', ['feed' => $name, 'status' => '404']);

        return response(Text::get('common.feeds.not_found')."\n", 404, ['Content-Type' => 'text/plain; charset=utf-8', 'Cache-Control' => 'no-store, private']);
    }

    private function unavailable(string $name, int $retryAfter, int $status): Response
    {
        $this->metrics->increment('doxland_web_feed_total', ['feed' => $name, 'status' => (string) $status]);

        return response(Text::get('common.feeds.unavailable')."\n", $status, [
            'Content-Type' => 'text/plain; charset=utf-8',
            'Cache-Control' => 'no-store, private',
            'Retry-After' => (string) max(1, min(3600, $retryAfter)),
        ]);
    }
}
