<?php

declare(strict_types=1);

namespace Tests\Feature\Round8;

use App\Core\Actor;
use App\Core\CoreUnavailable;
use App\Core\DiscoveryApi;
use App\Core\Ranks;
use App\Support\BlockCache;
use App\Support\Metrics;
use App\Support\Nav\PrefetchSlots;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Support\Facades\Http;
use InvalidArgumentException;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class CachesAndSlotsTest extends TestCase
{
    use FakesCore;

    public function test_four_prefetches_per_subject_may_be_in_flight(): void
    {
        $held = [];
        for ($i = 0; $i < PrefetchSlots::LIMIT; $i++) {
            $slots = app(PrefetchSlots::class);
            $this->assertTrue($slots->acquire('198.51.100.7'));
            $held[] = $slots;
        }
        $this->assertFalse(app(PrefetchSlots::class)->acquire('198.51.100.7'));
        $this->assertTrue(app(PrefetchSlots::class)->acquire('198.51.100.8'));
        $held[0]->release();
        $again = app(PrefetchSlots::class);
        $this->assertTrue($again->acquire('198.51.100.7'));
        $this->assertFalse(app(PrefetchSlots::class)->acquire('not an address'));
        $this->assertFalse(app(PrefetchSlots::class)->acquire(null));
        try {
            $again->acquire('198.51.100.9');
            $this->fail('a second slot was taken by one request');
        } catch (InvalidArgumentException) {
            $this->addToAssertionCount(1);
        }
        foreach ([...$held, $again] as $slots) {
            $slots->release();
            $slots->release();
        }
        $this->assertTrue(app(PrefetchSlots::class)->acquire('198.51.100.7'));
    }

    public function test_blocks_are_sealed_bounded_and_never_cache_a_failure(): void
    {
        $blocks = app(BlockCache::class);
        $calls = 0;
        $load = static function () use (&$calls): array {
            $calls++;

            return ['pick' => null];
        };
        $first = $blocks->remember('today', 'en', $load);
        $this->assertSame($first, $blocks->remember('today', 'en', $load));
        $this->assertSame(['pick' => null], $first);
        $this->assertSame(1, $calls);
        $stored = app(Cache::class)->get(BlockCache::name('today', 'en'));
        $this->assertIsString($stored);
        $this->assertStringNotContainsString('pick', $stored);
        $blocks->forget('today', 'en');
        $blocks->remember('today', 'en', $load);
        $this->assertSame(2, $calls);

        try {
            $blocks->remember('today', 'tr', static function (): array {
                throw new InvalidArgumentException('core said no');
            });
        } catch (InvalidArgumentException) {
            $this->addToAssertionCount(1);
        }
        $this->assertNull(app(Cache::class)->get(BlockCache::name('today', 'tr')));
        $big = $blocks->remember('today', 'de', static fn (): array => ['pick' => str_repeat('x', BlockCache::MAX_BYTES)]);
        $this->assertArrayHasKey('pick', $big);
        $this->assertNull(app(Cache::class)->get(BlockCache::name('today', 'de')));
        app(Cache::class)->put(BlockCache::name('today', 'ar'), 'not sealed', 60);
        $this->assertSame(['pick' => null], $blocks->remember('today', 'ar', $load));
        foreach ([['nope', 'en'], ['today', 'EN'], ['today', '../x']] as [$block, $key]) {
            try {
                BlockCache::name($block, $key);
                $this->fail('an unknown block or key was named');
            } catch (InvalidArgumentException) {
                $this->addToAssertionCount(1);
            }
        }
    }

    public function test_the_paste_of_the_day_is_kept_per_locale_and_a_veto_drops_every_locale(): void
    {
        $this->core('GET /today', Http::response(['pick' => null]));
        $api = app(DiscoveryApi::class);
        $actor = Actor::anonymous('198.51.100.7');
        app()->setLocale('en');
        $api->today($actor, null);
        $api->today($actor, null);
        app()->setLocale('tr');
        $api->today($actor, null);
        $this->assertCount(2, $this->coreRequests('GET /today'));
        $api->forgetToday();
        $api->today($actor, null);
        app()->setLocale('en');
        $api->today($actor, null);
        $this->assertCount(4, $this->coreRequests('GET /today'));
        $this->assertSame('pt-br', DiscoveryApi::localeKey('pt-BR'));
        $this->assertSame('en', DiscoveryApi::localeKey('../etc'));
    }

    public function test_rank_tiers_are_kept_for_a_minute_and_a_malformed_table_is_never_kept(): void
    {
        $ranks = app(Ranks::class);
        $actor = Actor::anonymous('198.51.100.7');
        $ranks->guestTier($actor);
        $ranks->guestTier($actor);
        $this->assertCount(1, $this->coreRequests('GET /ranks/limits'));
        app(Cache::class)->flush();
        $this->core('GET /ranks/limits', Http::response(['tiers' => []]));
        foreach ([1, 2] as $attempt) {
            try {
                $ranks->guestTier($actor);
                $this->fail('a malformed tier table was accepted');
            } catch (CoreUnavailable) {
                $this->addToAssertionCount($attempt);
            }
        }
        $this->assertCount(3, $this->coreRequests('GET /ranks/limits'));
    }

    public function test_byte_histograms_render_with_their_own_buckets(): void
    {
        $metrics = app(Metrics::class);
        $metrics->observeBytes('doxland_web_nav_bytes', ['route' => 'browse'], 3000);
        $metrics->observeBytes('doxland_web_nav_bytes', ['route' => 'browse'], 100_000_000);
        $text = $metrics->render();
        $this->assertStringContainsString('# TYPE doxland_web_nav_bytes histogram', $text);
        $this->assertMatchesRegularExpression('/doxland_web_nav_bytes_bucket\{route="browse",le="4096"\} [1-9]/', $text);
        $this->assertMatchesRegularExpression('/doxland_web_nav_bytes_sum\{route="browse"\} [0-9]+\n/', $text);
        try {
            $metrics->observeBytes('doxland_web_nav_seconds', ['route' => 'browse'], 1);
            $this->fail('a seconds histogram took bytes');
        } catch (InvalidArgumentException) {
            $this->addToAssertionCount(1);
        }
    }
}
