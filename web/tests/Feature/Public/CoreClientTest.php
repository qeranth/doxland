<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use App\Core\Actor;
use App\Core\CoreClient;
use App\Core\CoreUnavailable;
use App\Core\MisconfiguredService;
use App\Core\Signer;
use App\Support\Deadline;
use App\Support\Internal\Breakers;
use App\Support\Metrics;
use App\Support\RequestId;
use App\Support\Tracing\Spans;
use App\Support\Tracing\TraceContext;
use Illuminate\Http\Client\Factory as HttpFactory;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Sleep;
use InvalidArgumentException;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class CoreClientTest extends TestCase
{
    use FakesCore;

    private function client(): CoreClient
    {
        return $this->app->make(CoreClient::class);
    }

    private static function verify(Request $request): bool
    {
        $url = parse_url($request->url());
        $path = (string) ($url['path'] ?? '');
        $query = (string) ($url['query'] ?? '');
        $key = hex2bin(self::KEY_HEX);

        return is_string($key) && hash_equals(hash_hmac('sha256', Signer::canonicalString(
            $request->method(),
            $path,
            Signer::canonicalQuery($query),
            self::header($request, 'X-Doxland-Timestamp'),
            self::header($request, 'X-Doxland-Nonce'),
            self::header($request, 'X-Doxland-Key-Id'),
            self::header($request, 'X-Doxland-Actor'),
            self::header($request, 'X-Doxland-Actor-Name'),
            self::header($request, 'X-Doxland-Client-Ip'),
            $request->body(),
        ), $key), self::header($request, 'X-Doxland-Signature'));
    }

    public function test_get_requests_are_signed_and_encode_queries_strictly(): void
    {
        $this->core('GET /search', Http::response(['query' => 'x', 'items' => [], 'next' => null]));
        $actor = Actor::user('0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'moderator', 'mod_ayse', '2001:db8:1:2:aaaa:bbbb:cccc:dddd');
        $response = $this->client()->get('/search', ['q' => 'şifre a+b /x', 'limit' => 20], $actor);
        $this->assertTrue($response->ok());

        [$request] = $this->coreRequests('GET /search');
        $this->assertSame(self::CORE.'/internal/v1/search?q=%C5%9Fifre%20a%2Bb%20%2Fx&limit=20', $request->url());
        $this->assertTrue(self::verify($request));
        $this->assertSame('web-1', self::header($request, 'X-Doxland-Key-Id'));
        $this->assertSame('user:0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b:moderator', self::header($request, 'X-Doxland-Actor'));
        $this->assertSame('mod_ayse', self::header($request, 'X-Doxland-Actor-Name'));
        $this->assertSame('2001:db8:1:2:aaaa:bbbb:cccc:dddd', self::header($request, 'X-Doxland-Client-Ip'));
        $this->assertMatchesRegularExpression('/\A[1-9][0-9]{9}\z/', self::header($request, 'X-Doxland-Timestamp'));
        $this->assertLessThanOrEqual(2, abs(time() - (int) self::header($request, 'X-Doxland-Timestamp')));
        $this->assertMatchesRegularExpression('/\A[A-Za-z0-9_-]{22}\z/', self::header($request, 'X-Doxland-Nonce'));
        $this->assertMatchesRegularExpression('/\A[A-Za-z0-9-]{8,64}\z/', self::header($request, 'X-Request-Id'));
        $this->assertSame('', $request->body());
        $this->assertSame([], $request->header('Cookie'));
    }

    public function test_post_bodies_are_exact_json_and_signed(): void
    {
        $this->core('POST /pastes', Http::response(['ok' => true], 201));
        $content = "  leading spaces\r\nunicode ş </script>\t\n";
        $this->client()->post('/pastes', ['content' => $content, 'pow' => null], Actor::anonymous('::ffff:198.51.100.23'));
        [$request] = $this->coreRequests('POST /pastes');
        $this->assertTrue(self::verify($request));
        $this->assertSame('{"content":"  leading spaces\r\nunicode ş </script>\t\n","pow":null}', $request->body());
        $this->assertSame($content, $this->coreBody($request)['content']);
        $this->assertSame('application/json', self::header($request, 'Content-Type'));
        $this->assertSame('anon', self::header($request, 'X-Doxland-Actor'));
        $this->assertSame('-', self::header($request, 'X-Doxland-Actor-Name'));
        $this->assertSame('198.51.100.23', self::header($request, 'X-Doxland-Client-Ip'));
    }

    public function test_empty_post_body_sends_no_content(): void
    {
        $this->core('POST /comments/0199a2b4-0000-7000-8000-000000000001/delete', Http::response(null, 204));
        $response = $this->client()->post('/comments/0199a2b4-0000-7000-8000-000000000001/delete', [], Actor::anonymous('203.0.113.7'));
        $this->assertTrue($response->ok());
        [$request] = $this->coreRequests('POST /comments/0199a2b4-0000-7000-8000-000000000001/delete');
        $this->assertSame('', $request->body());
        $this->assertTrue(self::verify($request));
    }

    public function test_nonces_are_never_reused_across_calls_or_retries(): void
    {
        $calls = 0;
        $this->core('GET /stats', function () use (&$calls) {
            $calls++;

            return $calls === 1 ? Http::response(['error' => ['code' => 'overloaded']], 503) : Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1]);
        });
        $response = $this->client()->get('/stats', [], Actor::anonymous('203.0.113.7'));
        $this->assertTrue($response->ok());
        $nonces = array_map(static fn (Request $r): string => self::header($r, 'X-Doxland-Nonce'), $this->coreRequests('GET /stats'));
        $this->assertCount(2, $nonces);
        $this->assertCount(2, array_unique($nonces));
        Sleep::assertSleptTimes(1);
    }

    public function test_get_gives_up_after_one_retry_and_post_never_retries(): void
    {
        $this->core('GET /stats', Http::response(['error' => ['code' => 'overloaded']], 503));
        try {
            $this->client()->get('/stats', [], Actor::anonymous('203.0.113.7'));
            $this->fail('no exception');
        } catch (CoreUnavailable) {
            $this->assertCount(2, $this->coreRequests('GET /stats'));
        }

        $this->core('POST /pastes', Http::response(['error' => ['code' => 'overloaded']], 503));
        try {
            $this->client()->post('/pastes', ['a' => 1], Actor::anonymous('203.0.113.7'));
            $this->fail('no exception');
        } catch (CoreUnavailable) {
            $this->assertCount(1, $this->coreRequests('POST /pastes'));
        }
    }

    public function test_transport_failures_become_core_unavailable(): void
    {
        $this->core('GET /archive', Http::failedConnection());
        $this->expectException(CoreUnavailable::class);
        try {
            $this->client()->get('/archive', ['limit' => 50], Actor::anonymous('203.0.113.7'));
        } finally {
            $this->assertCount(2, $this->coreRequests('GET /archive'));
        }
    }

    public function test_rejected_signature_and_malformed_success_fail_closed(): void
    {
        $this->core('GET /stats', self::coreError(401, 'unauthorized'));
        try {
            $this->client()->get('/stats', [], Actor::anonymous('203.0.113.7'));
            $this->fail('401 accepted');
        } catch (CoreUnavailable) {
            $this->addToAssertionCount(1);
        }

        $this->core('GET /stats', Http::response('<html>not json</html>', 200, ['Content-Type' => 'text/html']));
        try {
            $this->client()->get('/stats', [], Actor::anonymous('203.0.113.7'));
            $this->fail('malformed accepted');
        } catch (CoreUnavailable) {
            $this->addToAssertionCount(1);
        }

        $this->core('GET /stats', Http::response('[1,2]', 200, ['Content-Type' => 'application/json']));
        $this->expectException(CoreUnavailable::class);
        $this->client()->get('/stats', [], Actor::anonymous('203.0.113.7'));
    }

    public function test_client_errors_are_returned_with_details(): void
    {
        $this->core('GET /pastes/Ab3dE5gH9jK1/view', Http::response(['error' => ['code' => 'rate_limited', 'message' => 'x', 'retry_after' => 42]], 429, ['Retry-After' => '42']));
        $response = $this->client()->get('/pastes/Ab3dE5gH9jK1/view', [], Actor::anonymous('203.0.113.7'));
        $this->assertSame(429, $response->status);
        $this->assertSame('rate_limited', $response->errorCode());
        $this->assertSame(42, $response->retryAfter());
    }

    public function test_decode_budget_marks_large_successes_as_oversized(): void
    {
        $this->core('GET /pastes/Ab3dE5gH9jK1/view', Http::response(['big' => str_repeat('x', 5000)]));
        $response = $this->client()->getWithin('/pastes/Ab3dE5gH9jK1/view', [], Actor::anonymous('203.0.113.7'), 1000);
        $this->assertTrue($response->oversized);
        $this->assertSame([], $response->json);
    }

    public function test_paths_and_queries_are_validated_before_sending(): void
    {
        $actor = Actor::anonymous('203.0.113.7');
        foreach (['/../admin', '/pastes/../x', 'pastes', '/a//b', '/a%2Fb', '/a?b=1', '/a/'] as $path) {
            try {
                $this->client()->get($path, [], $actor);
                $this->fail('accepted '.$path);
            } catch (InvalidArgumentException) {
                $this->addToAssertionCount(1);
            }
        }
        foreach ([['Bad' => '1'], ['q' => "\xff"], ['q' => str_repeat('x', 3000)]] as $query) {
            try {
                $this->client()->get('/search', $query, $actor);
                $this->fail('accepted query');
            } catch (InvalidArgumentException) {
                $this->addToAssertionCount(1);
            }
        }
        Http::assertNothingSent();
    }

    public function test_only_loopback_core_urls_are_accepted(): void
    {
        foreach (['https://evil.example:21091', 'http://10.0.0.1:21091', 'http://127.0.0.1:21091/x', 'http://user@127.0.0.1:21091', 'file:///etc/passwd'] as $url) {
            config(['doxland.core.internal_url' => $url]);
            try {
                new CoreClient(
                    $this->app->make(HttpFactory::class),
                    $this->app->make(Signer::class),
                    new RequestId,
                    $this->app->make(Metrics::class),
                    $this->app->make(Breakers::class)->core,
                    new Deadline,
                    new TraceContext,
                    $this->app->make(Spans::class),
                    config()->string('doxland.core.internal_url'),
                );
                $this->fail('accepted '.$url);
            } catch (MisconfiguredService $exception) {
                $this->assertSame('DOXLAND_CORE_INTERNAL_URL', $exception->variable);
            }
        }
    }
}
