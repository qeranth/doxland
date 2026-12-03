<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use App\Core\Actor;
use App\Core\CoreUnavailable;
use App\Core\Languages;
use App\Core\SiteStats;
use App\Support\Metrics;
use App\Support\ValkeyHealth;
use Exception;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\Http;
use InvalidArgumentException;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class ResilientReadsTest extends TestCase
{
    use FakesCore;

    private static function actor(): Actor
    {
        return Actor::anonymous('203.0.113.7');
    }

    public function test_languages_fall_back_to_the_stale_copy_when_core_is_down(): void
    {
        $this->assertSame(['text', 'python', 'rust'], $this->app->make(Languages::class)->ids(self::actor()));
        Cache::forget('languages');
        $this->app->forgetScopedInstances();
        $this->core('GET /languages', Http::failedConnection());
        $this->assertSame(['text', 'python', 'rust'], $this->app->make(Languages::class)->ids(self::actor()));

        Cache::flush();
        $this->app->forgetScopedInstances();
        $this->expectException(CoreUnavailable::class);
        $this->app->make(Languages::class)->ids(self::actor());
    }

    public function test_malformed_or_hostile_language_lists_are_refused(): void
    {
        foreach ([
            [],
            [['id' => 'python', 'name' => 'Python']],
            [['id' => 'text', 'name' => 'Plain'], ['id' => 'text', 'name' => 'Again']],
            [['id' => 'Text', 'name' => 'Plain']],
            array_map(static fn (int $i): array => ['id' => 'l'.$i, 'name' => 'L'], range(0, 512)),
        ] as $languages) {
            Cache::flush();
            $this->app->forgetScopedInstances();
            $this->core('GET /languages', Http::response(['languages' => $languages]));
            try {
                $this->app->make(Languages::class)->ids(self::actor());
                $this->fail('accepted a malformed language list');
            } catch (CoreUnavailable $exception) {
                $this->assertSame('malformed', $exception->reason);
            }
        }
        Cache::put('languages', [['id' => 'evil', 'name' => 'x']], 600);
        $this->app->forgetScopedInstances();
        $this->core('GET /languages', Http::response(['languages' => [['id' => 'text', 'name' => 'Plain text']]]));
        $this->assertSame(['text'], $this->app->make(Languages::class)->ids(self::actor()));
    }

    public function test_footer_counts_are_skipped_while_valkey_is_down_and_bounded_otherwise(): void
    {
        $this->app->make(ValkeyHealth::class)->failed(new Exception('down'));
        $this->assertNull($this->app->make(SiteStats::class)->footer(self::actor()));
        $this->assertSame([], $this->coreRequests('GET /stats'));

        $this->app->forgetScopedInstances();
        $this->travel(3)->seconds();
        $this->core('GET /stats', Http::response(['active_pastes' => -1, 'pastes_last_24h' => 5]));
        $this->assertNull($this->app->make(SiteStats::class)->footer(self::actor()));
        $this->core('GET /stats', Http::response(['active_pastes' => 10, 'pastes_last_24h' => 5]));
        $this->assertNull($this->app->make(SiteStats::class)->footer(self::actor()));
        $this->travel(16)->seconds();
        $this->assertSame(['active' => 10, 'today' => 5], $this->app->make(SiteStats::class)->footer(self::actor()));
    }

    public function test_metric_labels_take_route_names_and_gauges_render_after_counters(): void
    {
        $this->assertSame('doxland_web_page_cache_total{route="user.show.after",result="hit"}', Metrics::field('doxland_web_page_cache_total', ['route' => 'user.show.after', 'result' => 'hit']));
        foreach ([['route' => 'Home', 'result' => 'hit'], ['route' => 'home', 'result' => 'x"y'], ['result' => 'hit', 'route' => 'home']] as $labels) {
            try {
                Metrics::field('doxland_web_page_cache_total', $labels);
                $this->fail('accepted labels');
            } catch (InvalidArgumentException) {
                $this->addToAssertionCount(1);
            }
        }
        $text = $this->app->make(Metrics::class)->render([
            ['name' => 'doxland_web_core_breaker_state', 'labels' => ['state' => 'closed'], 'value' => 1],
            ['name' => 'doxland_web_core_breaker_state', 'labels' => ['state' => 'open'], 'value' => 0],
            ['name' => 'doxland_web_valkey_up', 'labels' => [], 'value' => 1],
        ]);
        $this->assertSame(1, mb_substr_count($text, '# TYPE doxland_web_core_breaker_state gauge'));
        $this->assertStringContainsString("doxland_web_core_breaker_state{state=\"open\"} 0\n", $text);
        $this->assertStringContainsString("doxland_web_valkey_up 1\n", $text);
        $this->assertStringContainsString('# TYPE doxland_web_page_cache_total counter', $text);
        $this->expectException(InvalidArgumentException::class);
        $this->app->make(Metrics::class)->render([['name' => 'evil{x="1"}', 'labels' => [], 'value' => 1]]);
    }

    public function test_the_metrics_endpoint_reports_breaker_and_valkey_gauges_to_loopback_only(): void
    {
        $text = (string) $this->get('/_internal/metrics')->assertOk()->getContent();
        $this->assertStringContainsString('doxland_web_core_breaker_state{state="closed"} 1', $text);
        $this->assertStringContainsString('doxland_web_core_breaker_state{state="half_open"} 0', $text);
        $this->assertStringContainsString('doxland_web_valkey_up 1', $text);
        $this->withHeader('Forwarded', 'for=1.2.3.4')->get('/_internal/metrics')->assertNotFound();
        $this->flushHeaders();
        $this->withServerVariables(['REMOTE_ADDR' => '198.51.100.9'])->get('/_internal/metrics')->assertNotFound();
    }

    public function test_the_metrics_endpoint_still_answers_while_valkey_is_down(): void
    {
        $this->app->make(ValkeyHealth::class)->failed(new Exception('down'));
        $text = (string) $this->get('/_internal/metrics')->assertOk()->getContent();
        $this->assertStringContainsString('doxland_web_valkey_up 0', $text);
        $this->assertStringContainsString('# TYPE doxland_web_logins_total counter', $text);
    }
}
