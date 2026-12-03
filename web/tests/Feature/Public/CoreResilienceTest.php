<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreUnavailable;
use App\Core\MisconfiguredService;
use App\Support\Clock;
use App\Support\Deadline;
use App\Support\Internal\Breakers;
use App\Support\Internal\CircuitBreaker;
use App\Support\Logging\JsonLineFormatter;
use App\Support\Metrics;
use App\Support\StateFile;
use App\Support\Tracing\TraceContext;
use DateTimeImmutable;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Log;
use Illuminate\Support\Sleep;
use Monolog\Level;
use Monolog\LogRecord;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class CoreResilienceTest extends TestCase
{
    use FakesCore;

    private function client(): CoreClient
    {
        $this->app->make(Deadline::class)->begin(null, false);

        return $this->app->make(CoreClient::class);
    }

    private static function actor(): Actor
    {
        return Actor::anonymous('203.0.113.7');
    }

    private function breakerState(): string
    {
        return $this->app->make(Breakers::class)->core->state();
    }

    private function fail500(int $times): void
    {
        $this->core('POST /pastes', Http::response(['error' => ['code' => 'internal']], 500));
        for ($i = 0; $i < $times; $i++) {
            try {
                $this->client()->post('/pastes', ['a' => 1], self::actor());
            } catch (CoreUnavailable) {
                $this->addToAssertionCount(1);
            }
        }
    }

    public function test_every_call_carries_a_child_traceparent_and_the_downstream_deadline(): void
    {
        $this->freezeTime();
        $trace = $this->app->make(TraceContext::class);
        $trace->begin('00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01', 'vendor=opaque,other@sys=1', true, 0.0);
        $deadline = $this->app->make(Deadline::class);
        $deadline->begin((string) (Clock::nowMs() + 20_000), true);

        $this->app->make(CoreClient::class)->get('/stats', [], self::actor());
        $this->app->make(CoreClient::class)->get('/stats', [], self::actor());

        $requests = $this->coreRequests('GET /stats');
        $this->assertCount(2, $requests);
        $spans = [];
        foreach ($requests as $request) {
            $header = self::header($request, 'traceparent');
            $parsed = TraceContext::parse($header);
            $this->assertNotNull($parsed);
            $this->assertSame('4bf92f3577b34da6a3ce929d0e0e4736', $parsed['trace_id']);
            $this->assertTrue($parsed['sampled']);
            $this->assertNotSame('00f067aa0ba902b7', $parsed['span_id']);
            $this->assertNotSame($trace->spanId(), $parsed['span_id']);
            $spans[] = $parsed['span_id'];
            $this->assertSame('vendor=opaque,other@sys=1', self::header($request, 'tracestate'));
            $this->assertSame((string) ($deadline->at() - Deadline::MARGIN_MS), self::header($request, Deadline::HEADER));
        }
        $this->assertCount(2, array_unique($spans));
    }

    public function test_an_exhausted_deadline_answers_without_calling_core(): void
    {
        $this->freezeTime();
        $this->app->make(Deadline::class)->begin((string) (Clock::nowMs() + Deadline::MARGIN_MS + Deadline::MIN_CALL_MS - 1), true);
        try {
            $this->app->make(CoreClient::class)->get('/stats', [], self::actor());
            $this->fail('called core');
        } catch (CoreUnavailable $exception) {
            $this->assertSame('deadline', $exception->reason);
            $this->assertSame(5, $exception->retryAfter);
        }
        Http::assertNothingSent();
    }

    public function test_the_get_retry_is_skipped_when_less_than_a_second_remains(): void
    {
        $this->freezeTime();
        $this->app->make(Deadline::class)->begin((string) (Clock::nowMs() + Deadline::MARGIN_MS + 900), true);
        $this->core('GET /stats', Http::response(['error' => ['code' => 'overloaded']], 503));
        $this->expectException(CoreUnavailable::class);
        try {
            $this->app->make(CoreClient::class)->get('/stats', [], self::actor());
        } finally {
            $this->assertCount(1, $this->coreRequests('GET /stats'));
            Sleep::assertNeverSlept();
        }
    }

    public function test_untrusted_or_malformed_deadlines_fall_back_and_far_ones_are_clamped(): void
    {
        $this->freezeTime();
        $now = Clock::nowMs();
        $deadline = new Deadline;
        $deadline->begin((string) ($now + 1000), false);
        $this->assertSame($now + Deadline::DEFAULT_MS, $deadline->at());
        foreach (['', 'soon', '-5', '0x10', '1e12', str_repeat('9', 20)] as $bad) {
            $deadline->begin($bad, true);
            $this->assertSame($now + Deadline::DEFAULT_MS, $deadline->at(), $bad);
        }
        $deadline->begin((string) ($now + 900_000), true);
        $this->assertSame($now + Deadline::MAX_MS, $deadline->at());
        $deadline->begin((string) ($now - 5000), true);
        $this->assertSame($now, $deadline->at());
        $this->assertLessThan(Deadline::MIN_CALL_MS, $deadline->remainingMs());
    }

    public function test_the_breaker_opens_after_twenty_calls_with_half_failures_and_fails_fast(): void
    {
        $this->freezeTime();
        $this->core('GET /stats', Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1]));
        for ($i = 0; $i < 10; $i++) {
            $this->client()->get('/stats', [], self::actor());
        }
        $this->fail500(9);
        $this->assertSame(CircuitBreaker::CLOSED, $this->breakerState());
        $this->fail500(1);
        $this->assertSame(CircuitBreaker::OPEN, $this->breakerState());

        $before = count(Http::recorded());
        try {
            $this->client()->get('/stats', [], self::actor());
            $this->fail('breaker let a call through');
        } catch (CoreUnavailable $exception) {
            $this->assertSame('breaker_open', $exception->reason);
            $this->assertSame(CircuitBreaker::OPEN_SECONDS, $exception->retryAfter);
        }
        $this->assertCount($before, Http::recorded());
        $this->assertStringContainsString('doxland_web_core_breaker_state{state="open"} 1', $this->app->make(Metrics::class)->render([
            ['name' => 'doxland_web_core_breaker_state', 'labels' => ['state' => 'open'], 'value' => $this->breakerState() === 'open' ? 1 : 0],
        ]));
    }

    public function test_client_errors_and_rate_limits_never_trip_the_breaker(): void
    {
        $this->freezeTime();
        $this->core('GET /pastes/Ab3dE5gH9jK1/view', self::coreError(429, 'rate_limited', ['retry_after' => 5]));
        for ($i = 0; $i < 30; $i++) {
            $this->assertSame(429, $this->client()->get('/pastes/Ab3dE5gH9jK1/view', [], self::actor())->status);
        }
        $this->assertSame(CircuitBreaker::CLOSED, $this->breakerState());
    }

    public function test_failures_outside_the_ten_second_window_are_forgotten(): void
    {
        $this->freezeTime();
        $this->fail500(15);
        $this->travel(11)->seconds();
        $this->fail500(5);
        $this->assertSame(CircuitBreaker::CLOSED, $this->breakerState());
    }

    public function test_half_open_probes_close_after_three_successes_and_a_failed_probe_doubles_the_wait(): void
    {
        $this->freezeTime();
        $this->fail500(20);
        $this->assertSame(CircuitBreaker::OPEN, $this->breakerState());

        $this->travel(15)->seconds();
        $this->assertSame(CircuitBreaker::HALF_OPEN, $this->breakerState());
        $this->core('POST /pastes', Http::response(['error' => ['code' => 'internal']], 500));
        try {
            $this->client()->post('/pastes', ['a' => 1], self::actor());
        } catch (CoreUnavailable $exception) {
            $this->assertSame('status', $exception->reason);
        }
        $this->assertSame(CircuitBreaker::OPEN, $this->breakerState());
        $this->travel(29)->seconds();
        try {
            $this->client()->post('/pastes', ['a' => 1], self::actor());
            $this->fail('probe allowed too early');
        } catch (CoreUnavailable $exception) {
            $this->assertSame('breaker_open', $exception->reason);
            $this->assertSame(1, $exception->retryAfter);
        }
        $this->travel(1)->seconds();

        $this->core('GET /stats', Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1]));
        $this->client()->get('/stats', [], self::actor());
        try {
            $this->client()->get('/stats', [], self::actor());
            $this->fail('second probe within two seconds');
        } catch (CoreUnavailable $exception) {
            $this->assertSame('breaker_open', $exception->reason);
            $this->assertSame(2, $exception->retryAfter);
        }
        $this->travel(2)->seconds();
        $this->client()->get('/stats', [], self::actor());
        $this->assertSame(CircuitBreaker::HALF_OPEN, $this->breakerState());
        $this->travel(2)->seconds();
        $this->client()->get('/stats', [], self::actor());
        $this->assertSame(CircuitBreaker::CLOSED, $this->breakerState());
        $this->client()->get('/stats', [], self::actor());
        $this->assertCount(4, $this->coreRequests('GET /stats'));
    }

    public function test_the_open_period_doubles_up_to_sixty_seconds(): void
    {
        $this->freezeTime();
        $this->fail500(20);
        $waits = [];
        for ($round = 0; $round < 4; $round++) {
            $state = CircuitBreaker::normalise((new StateFile(config()->string('doxland.core.breaker_file')))->read());
            $waits[] = $state['open_for'];
            $this->travel($state['open_for'])->seconds();
            $this->fail500(1);
        }
        $this->assertSame([15, 30, 60, 60], $waits);
    }

    public function test_a_corrupt_or_hostile_state_file_resets_to_closed(): void
    {
        $file = config()->string('doxland.core.breaker_file');
        mkdir(dirname($file), 0700, true);
        foreach (['{not json', '[1,2,3]', '{"state":"open","opened_at":-1,"open_for":15,"probe_at":0,"successes":0}', '{"state":"open","opened_at":0,"open_for":99999,"probe_at":0,"successes":0}', str_repeat('x', StateFile::MAX_BYTES + 10)] as $content) {
            file_put_contents($file, $content);
            $this->assertSame(CircuitBreaker::CLOSED, $this->breakerState());
            $this->client()->get('/stats', [], self::actor());
        }
        $this->assertSame(0600, fileperms($file) & 0777);
    }

    public function test_an_unwritable_state_directory_degrades_to_no_breaker(): void
    {
        config(['doxland.core.breaker_file' => $this->stateDirectory().'/missing/blocked/core.json']);
        mkdir($this->stateDirectory(), 0700, true);
        file_put_contents($this->stateDirectory().'/missing', 'a file where the directory should be');
        $this->assertTrue($this->client()->get('/stats', [], self::actor())->ok());
    }

    public function test_a_timed_out_call_is_not_retried_and_later_calls_of_the_request_fail_at_once(): void
    {
        config(['doxland.core.timeout' => 0.2, 'doxland.core.connect_timeout' => 0.1]);
        $calls = 0;
        $this->core('GET /pastes/Ab3dE5gH9jK1/view', static function (Request $request) use (&$calls) {
            $calls++;
            usleep(260_000);

            return Http::failedConnection('cURL error 28: Operation timed out')($request);
        });
        $this->core('GET /stats', Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1]));
        $client = $this->client();
        try {
            $client->get('/pastes/Ab3dE5gH9jK1/view', [], self::actor());
            $this->fail('a timed-out call must fail');
        } catch (CoreUnavailable $unavailable) {
            $this->assertSame('transport', $unavailable->reason);
        }
        $this->assertSame(1, $calls, 'a timeout spent the budget, so it is not retried');
        $started = microtime(true);
        try {
            $client->get('/stats', [], self::actor());
            $this->fail('core stays unresponsive for the rest of the request');
        } catch (CoreUnavailable) {
            $this->assertLessThan(0.05, microtime(true) - $started);
        }
        $this->assertSame([], $this->coreRequests('GET /stats'));
    }

    public function test_a_fast_connection_failure_is_still_retried_once(): void
    {
        $calls = 0;
        $this->core('GET /stats', static function (Request $request) use (&$calls) {
            $calls++;

            return $calls === 1 ? Http::failedConnection('cURL error 7: Connection refused')($request) : Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1]);
        });
        $this->assertTrue($this->client()->get('/stats', [], self::actor())->ok());
        $this->assertSame(2, $calls);
    }

    public function test_a_503_that_names_its_retry_time_is_not_retried(): void
    {
        $this->core('GET /stats', Http::response(['error' => ['code' => 'service_unavailable']], 503, ['Retry-After' => '5']));
        try {
            $this->client()->get('/stats', [], self::actor());
            $this->fail('a 503 must fail');
        } catch (CoreUnavailable) {
            $this->addToAssertionCount(1);
        }
        $this->assertCount(1, $this->coreRequests('GET /stats'));
        Sleep::assertNeverSlept();
    }

    public function test_redirects_from_core_are_failures(): void
    {
        $this->core('POST /pastes', Http::response('', 302, ['Location' => 'http://evil.example/']));
        $this->expectException(CoreUnavailable::class);
        $this->client()->post('/pastes', ['a' => 1], self::actor());
    }

    public function test_oversized_request_bodies_are_answered_locally(): void
    {
        $response = $this->client()->post('/pastes', ['content' => str_repeat("\x01", 3_000_000)], self::actor());
        $this->assertSame(413, $response->status);
        $this->assertSame('payload_too_large', $response->errorCode());
        Http::assertNothingSent();
    }

    public function test_requests_from_the_edge_continue_its_trace_and_deadline_and_others_do_not(): void
    {
        $this->core('GET /feed/home', Http::response(['pinned' => [], 'recent' => []]));
        $this->freezeTime();
        $deadline = (string) (Clock::nowMs() + 12_000);
        $this->withHeaders([
            'traceparent' => '00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01',
            Deadline::HEADER => $deadline,
        ])->get('/')->assertOk();
        $sent = $this->coreRequests('GET /feed/home');
        $this->assertCount(1, $sent);
        $this->assertStringStartsWith('00-0af7651916cd43dd8448eb211c80319c-', self::header($sent[0], 'traceparent'));
        $this->assertSame((string) ((int) $deadline - Deadline::MARGIN_MS), self::header($sent[0], Deadline::HEADER));

        $this->core('GET /archive', Http::response(['items' => [], 'next' => null]));
        $this->withServerVariables(['REMOTE_ADDR' => '198.51.100.9'])->withHeaders([
            'traceparent' => '00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01',
            Deadline::HEADER => $deadline,
        ])->get('/archive')->assertOk();
        $untrusted = $this->coreRequests('GET /archive');
        $this->assertCount(1, $untrusted);
        $this->assertStringStartsNotWith('00-0af7651916cd43dd8448eb211c80319c-', self::header($untrusted[0], 'traceparent'));
        $this->assertStringEndsWith('-00', self::header($untrusted[0], 'traceparent'));
        $this->assertSame((string) (Clock::nowMs() + Deadline::DEFAULT_MS - Deadline::MARGIN_MS), self::header($untrusted[0], Deadline::HEADER));
    }

    public function test_invalid_traceparents_start_a_new_root(): void
    {
        foreach ([
            '00-00000000000000000000000000000000-b7ad6b7169203331-01',
            '00-0af7651916cd43dd8448eb211c80319c-0000000000000000-01',
            '01-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01',
            '00-0AF7651916CD43DD8448EB211C80319C-b7ad6b7169203331-01',
            '00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01-extra',
            '',
        ] as $header) {
            $trace = new TraceContext;
            $trace->begin($header, 'a=b', true, 0.0);
            $this->assertNotSame('0af7651916cd43dd8448eb211c80319c', $trace->traceId(), $header);
            $this->assertNull($trace->parentSpanId());
            $this->assertNull($trace->state());
            $this->assertFalse($trace->sampled());
        }
    }

    public function test_tracestate_follows_the_w3c_grammar_and_limits(): void
    {
        $this->assertSame('a=1,b@c=2', TraceContext::tracestate(' a=1 ,, b@c=2 '));
        $this->assertNull(TraceContext::tracestate('A=1'));
        $this->assertNull(TraceContext::tracestate('a=1,a=2'));
        $this->assertNull(TraceContext::tracestate('a=x,y'));
        $this->assertNull(TraceContext::tracestate('a=has=equals'));
        $this->assertNull(TraceContext::tracestate(str_repeat('a', 513)));
        $members = implode(',', array_map(static fn (int $i): string => 'k'.$i.'=v', range(1, 33)));
        $this->assertNull(TraceContext::tracestate($members));
        $this->assertNotNull(TraceContext::tracestate(implode(',', array_map(static fn (int $i): string => 'k'.$i.'=v', range(1, 32)))));
    }

    public function test_sampling_ratio_is_validated_and_applied_to_new_roots(): void
    {
        $this->assertSame(0.0, TraceContext::ratio(null));
        $this->assertSame(0.25, TraceContext::ratio('0.25'));
        $this->assertSame(1.0, TraceContext::ratio('1'));
        foreach (['-0.1', '1.5', 'half', '2'] as $bad) {
            try {
                TraceContext::ratio($bad);
                $this->fail('accepted '.$bad);
            } catch (MisconfiguredService $exception) {
                $this->assertSame('DOXLAND_TRACE_SAMPLE_RATIO', $exception->variable);
            }
        }
        $always = new TraceContext;
        $always->begin(null, null, true, 1.0);
        $this->assertTrue($always->sampled());
        $this->assertStringEndsWith('-01', $always->headerFor(TraceContext::newSpanId()));
        $never = new TraceContext;
        $never->begin(null, null, true, 0.0);
        $this->assertFalse($never->sampled());
    }

    public function test_log_lines_carry_trace_and_span_ids(): void
    {
        $formatter = new JsonLineFormatter;
        $line = $formatter->format(new LogRecord(
            new DateTimeImmutable('2026-10-31T09:00:00Z'),
            'web',
            Level::Info,
            'request',
            ['trace_id' => '0af7651916cd43dd8448eb211c80319c', 'span_id' => 'b7ad6b7169203331', 'secret' => 'x'],
        ));
        $this->assertStringContainsString('"trace_id":"0af7651916cd43dd8448eb211c80319c"', $line);
        $this->assertStringContainsString('"span_id":"b7ad6b7169203331"', $line);
        $this->assertStringNotContainsString('secret', $line);
    }

    public function test_requests_carry_trace_ids_in_their_log_context(): void
    {
        $this->core('GET /feed/home', Http::response(['pinned' => [], 'recent' => []]));
        $this->withHeaders(['traceparent' => '00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-00'])->get('/')->assertOk();
        $context = Log::sharedContext();
        $this->assertSame('0af7651916cd43dd8448eb211c80319c', $context['trace_id'] ?? null);
        $spanId = $context['span_id'] ?? null;
        $this->assertIsString($spanId);
        $this->assertMatchesRegularExpression('/\A[0-9a-f]{16}\z/', $spanId);
        $this->assertNotSame('b7ad6b7169203331', $context['span_id'] ?? null);
        $this->assertCount(1, array_filter(
            $this->coreRequests('GET /feed/home'),
            static fn (Request $request): bool => str_ends_with(self::header($request, 'traceparent'), '-00'),
        ));
    }
}
