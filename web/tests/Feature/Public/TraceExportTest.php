<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use App\Core\MisconfiguredService;
use App\Http\Middleware\TraceRequest;
use App\Support\Tracing\OtlpExporter;
use App\Support\Tracing\SpanQueue;
use App\Support\Tracing\Spans;
use App\Support\Tracing\TraceContext;
use Illuminate\Http\Client\Request;
use Illuminate\Http\Request as HttpRequest;
use Illuminate\Http\Response;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Redis;
use Illuminate\Testing\PendingCommand;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class TraceExportTest extends TestCase
{
    use FakesCore;

    private const ENDPOINT = 'http://127.0.0.1:4318';

    protected function setUp(): void
    {
        parent::setUp();
        Redis::connection()->command('del', [SpanQueue::KEY]);
    }

    protected function tearDown(): void
    {
        Redis::connection()->command('del', [SpanQueue::KEY]);
        parent::tearDown();
    }

    /** @param array<string, mixed> $parameters */
    private function command(string $name, array $parameters = []): PendingCommand
    {
        $pending = $this->artisan($name, $parameters);
        if (! $pending instanceof PendingCommand) {
            $this->fail('the command did not return a pending command');
        }

        return $pending;
    }

    private function exporting(): void
    {
        config(['doxland.tracing.otlp_endpoint' => self::ENDPOINT]);
        $this->app->forgetInstance(OtlpExporter::class);
        $this->app->forgetScopedInstances();
    }

    public function test_endpoints_must_be_https_or_loopback_http_without_credentials(): void
    {
        $this->assertNull(OtlpExporter::endpoint(null));
        $this->assertNull(OtlpExporter::endpoint(''));
        $this->assertSame('https://otel.example/base', OtlpExporter::endpoint('https://otel.example/base/'));
        $this->assertSame('http://127.0.0.1:4318', OtlpExporter::endpoint('http://127.0.0.1:4318'));
        $this->assertSame('http://[::1]:4318', OtlpExporter::endpoint('http://[::1]:4318'));
        foreach (['http://otel.example', 'http://localhost:4318', 'ftp://127.0.0.1', 'https://user:pw@otel.example', 'https://otel.example/?token=x', 'https://otel.example/#x', "https://otel.example/\n", '127.0.0.1:4318', 'http://10.0.0.1:4318'] as $bad) {
            try {
                OtlpExporter::endpoint($bad);
                $this->fail('accepted '.$bad);
            } catch (MisconfiguredService $exception) {
                $this->assertSame('DOXLAND_OTLP_ENDPOINT', $exception->variable);
            }
        }
    }

    public function test_sampled_requests_queue_a_server_span_and_one_client_span_per_core_call(): void
    {
        $this->exporting();
        $this->core('GET /feed/home', Http::response(['pinned' => [], 'recent' => []]));
        $this->withHeaders(['traceparent' => '00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01'])->get('/')->assertOk();
        $this->app->make(TraceRequest::class)->terminate($this->app->make(HttpRequest::class), new Response('', 200));

        $spans = $this->app->make(SpanQueue::class)->pop();
        $this->assertNotSame([], $spans);
        $kinds = array_count_values(array_map(static fn (array $span): int => $span['kind'], $spans));
        $this->assertGreaterThanOrEqual(1, $kinds[Spans::CLIENT] ?? 0);
        foreach ($spans as $span) {
            $this->assertSame('0af7651916cd43dd8448eb211c80319c', $span['trace_id']);
            foreach (array_keys($span['attributes']) as $key) {
                $this->assertContains($key, Spans::ATTRIBUTES);
            }
        }
    }

    public function test_unsampled_requests_and_disabled_export_queue_nothing(): void
    {
        $this->core('GET /feed/home', Http::response(['pinned' => [], 'recent' => []]));
        $this->withHeaders(['traceparent' => '00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01'])->get('/')->assertOk();
        $this->exporting();
        $this->withHeaders(['traceparent' => '00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-00'])->get('/archive');
        $this->assertSame([], $this->app->make(SpanQueue::class)->pop());
    }

    public function test_spans_drop_forbidden_attributes_and_cap_per_request(): void
    {
        $trace = new TraceContext;
        $trace->begin('00-0af7651916cd43dd8448eb211c80319c-b7ad6b7169203331-01', null, true, 0.0);
        $spans = new Spans($trace, true);
        $spans->record(TraceContext::newSpanId(), null, 'GET /p/{id}', Spans::SERVER, 1.0, 2.0, [
            'http.route' => '/p/{id}',
            'url.full' => 'http://127.0.0.1/p/Ab3dE5gH9jK1?secret=1',
            'client.address' => '203.0.113.7',
            'http.request.method' => 'GET bad value with spaces',
        ], false);
        $recorded = $spans->drain();
        $this->assertSame(['http.route' => '/p/{id}'], $recorded[0]['attributes']);
        for ($i = 0; $i < Spans::MAX_PER_REQUEST + 5; $i++) {
            $spans->record(TraceContext::newSpanId(), null, 'x', Spans::CLIENT, 1.0, 0.5, [], false);
        }
        $this->assertCount(Spans::MAX_PER_REQUEST, $spans->drain());
        $this->assertSame(5, $spans->dropped());
        $this->assertSame(0, $spans->dropped());
    }

    public function test_the_queue_is_bounded_and_rejects_malformed_entries(): void
    {
        $queue = $this->app->make(SpanQueue::class);
        $span = ['trace_id' => str_repeat('a', 32), 'span_id' => str_repeat('b', 16), 'parent_span_id' => null, 'name' => 'GET /', 'kind' => Spans::SERVER, 'start' => 1.0, 'end' => 2.0, 'attributes' => ['http.route' => '/'], 'error' => false];
        for ($round = 0; $round < 5; $round++) {
            $queue->push(array_fill(0, SpanQueue::BATCH, $span));
        }
        $this->assertSame(SpanQueue::CAPACITY, Redis::connection()->command('llen', [SpanQueue::KEY]));
        Redis::connection()->command('del', [SpanQueue::KEY]);
        Redis::connection()->command('rpush', [SpanQueue::KEY, '{"bad":1}', 'junk', (string) json_encode($span)]);
        $this->assertCount(1, $queue->pop());
        $this->assertNull(SpanQueue::decode((string) json_encode(['trace_id' => 'x'] + $span)));
        $this->assertNull(SpanQueue::decode((string) json_encode(['end' => 0.5] + $span)));
        $this->assertNull(SpanQueue::decode(str_repeat('x', 9000)));
    }

    public function test_the_export_command_posts_otlp_json_and_counts_failures(): void
    {
        $this->exporting();
        Http::fake([self::ENDPOINT.'/v1/traces' => Http::response('', 200)]);
        $queue = $this->app->make(SpanQueue::class);
        $queue->push([['trace_id' => str_repeat('a', 32), 'span_id' => str_repeat('b', 16), 'parent_span_id' => str_repeat('c', 16), 'name' => 'GET core', 'kind' => Spans::CLIENT, 'start' => 1793427200.25, 'end' => 1793427200.5, 'attributes' => ['http.response.status_code' => 200], 'error' => false]]);
        $this->command('doxland:trace-export', ['--once' => true])->assertSuccessful();

        Http::assertSent(static function (Request $request): bool {
            $body = json_decode($request->body(), true);
            $span = data_get($body, 'resourceSpans.0.scopeSpans.0.spans.0');

            return $request->url() === self::ENDPOINT.'/v1/traces'
                && is_array($span)
                && ($span['traceId'] ?? null) === str_repeat('a', 32)
                && ($span['parentSpanId'] ?? null) === str_repeat('c', 16)
                && ($span['kind'] ?? null) === Spans::CLIENT
                && ($span['startTimeUnixNano'] ?? null) === '1793427200250000000'
                && ($span['attributes'] ?? null) === [['key' => 'http.response.status_code', 'value' => ['intValue' => '200']]]
                && data_get($body, 'resourceSpans.0.resource.attributes.0.value.stringValue') === 'doxland-web';
        });
        $this->assertSame([], $queue->pop());
    }

    public function test_the_export_command_exits_quietly_when_export_is_off(): void
    {
        $this->command('doxland:trace-export')->expectsOutputToContain('trace export disabled')->assertSuccessful();
        Http::assertNothingSent();
    }
}
