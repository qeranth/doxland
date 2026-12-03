<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use App\Core\Actor;
use App\Core\MisconfiguredService;
use App\Core\Signer;
use App\Pay\PayClient;
use App\Pay\PayUnavailable;
use App\Providers\AppServiceProvider;
use App\Support\Deadline;
use App\Support\Internal\Breakers;
use App\Support\Internal\CircuitBreaker;
use App\Support\Internal\ServiceClient;
use App\Support\Internal\ServiceRefusal;
use App\Support\Metrics;
use App\Support\RequestId;
use App\Support\Tracing\Spans;
use App\Support\Tracing\TraceContext;
use App\Telegram\TgClient;
use App\Telegram\TgUnavailable;
use Illuminate\Http\Client\Factory as HttpFactory;
use Illuminate\Support\Facades\Http;
use InvalidArgumentException;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\Support\PayFixtures;
use Tests\TestCase;

final class ServiceClientTest extends TestCase
{
    use FakesCore;

    private const USER = '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b';

    private function actor(): Actor
    {
        return Actor::user(self::USER, 'user', 'alice_01', '2001:db8::7');
    }

    public function test_each_service_has_its_own_signature_prefix_and_never_sees_the_client_address(): void
    {
        $this->pay('GET /account', Http::response(PayFixtures::account()));
        $this->tg('GET /links/'.self::USER, Http::response(PayFixtures::unlinked()));
        $this->app->make(PayClient::class)->account($this->actor());
        $this->app->make(TgClient::class)->link($this->actor(), self::USER);
        [$pay] = $this->serviceRequests('pay', 'GET /account');
        [$tg] = $this->serviceRequests('tg', 'GET /links/'.self::USER);
        $this->assertTrue(self::signedFor($pay, 'pay'));
        $this->assertFalse(self::signedFor($pay, 'tg'));
        $this->assertTrue(self::signedFor($tg, 'tg'));
        $this->assertFalse(self::signedFor($tg, 'pay'));
        foreach ([$pay, $tg] as $request) {
            $this->assertSame('-', $request->header('X-Doxland-Client-Ip')[0]);
            $this->assertSame('web-1', $request->header('X-Doxland-Key-Id')[0]);
            $this->assertSame('user:'.self::USER.':user', $request->header('X-Doxland-Actor')[0]);
            $this->assertMatchesRegularExpression('/\A00-[0-9a-f]{32}-[0-9a-f]{16}-0[01]\z/', self::header($request, 'traceparent'));
            $this->assertNotSame('', $request->header(Deadline::HEADER)[0] ?? '');
        }
        $canonical = Signer::canonicalString('GET', '/internal/v1/account', '', '1', str_repeat('A', 22), 'web-1', 'anon', '-', '-', '', Signer::PAY_ALGORITHM);
        $this->assertStringStartsWith("DOXLAND-PAY-HMAC-SHA256\nGET\n", $canonical);
        $this->expectException(InvalidArgumentException::class);
        Signer::canonicalString('GET', '/x', '', '1', str_repeat('A', 22), 'web-1', 'anon', '-', '-', '', 'DOXLAND-EVIL');
    }

    public function test_shared_or_malformed_keys_and_non_loopback_urls_refuse_to_build(): void
    {
        config(['doxland.pay.key' => self::KEY_HEX]);
        $this->assertMisconfigured('DOXLAND_PAY_HMAC_KEY', fn (): ServiceClient => AppServiceProvider::serviceClient($this->app, 'pay', Signer::PAY_ALGORITHM, 'DOXLAND_PAY_HMAC_KEY'));
        config(['doxland.pay.key' => self::PAY_KEY_HEX, 'doxland.tg.key' => self::PAY_KEY_HEX]);
        $this->assertMisconfigured('DOXLAND_TG_HMAC_KEY', fn (): ServiceClient => AppServiceProvider::serviceClient($this->app, 'tg', Signer::TG_ALGORITHM, 'DOXLAND_TG_HMAC_KEY'));
        config(['doxland.tg.key' => 'ABCD']);
        $this->assertMisconfigured('DOXLAND_TG_HMAC_KEY', fn (): ServiceClient => AppServiceProvider::serviceClient($this->app, 'tg', Signer::TG_ALGORITHM, 'DOXLAND_TG_HMAC_KEY'));
        config(['doxland.tg.key' => self::TG_KEY_HEX, 'doxland.tg.key_id' => 'tgbot-1']);
        $this->assertMisconfigured('DOXLAND_TG_HMAC_KEY_ID', fn (): ServiceClient => AppServiceProvider::serviceClient($this->app, 'tg', Signer::TG_ALGORITHM, 'DOXLAND_TG_HMAC_KEY'));
        foreach (['https://pay.example', 'http://10.0.0.5:21100', 'http://127.0.0.1:21100/x', 'http://user@127.0.0.1:21100'] as $url) {
            config(['doxland.pay.internal_url' => $url]);
            $this->assertMisconfigured('DOXLAND_PAY_INTERNAL_URL', fn (): ServiceClient => AppServiceProvider::serviceClient($this->app, 'pay', Signer::PAY_ALGORITHM, 'DOXLAND_PAY_HMAC_KEY'));
        }
        config(['doxland.tg.bot_username' => 'bad name']);
        $this->assertMisconfigured('DOXLAND_TG_BOT_USERNAME', fn (): string => AppServiceProvider::telegramName(config('doxland.tg.bot_username'), 'DOXLAND_TG_BOT_USERNAME'));
    }

    public function test_a_signer_cannot_serve_another_service(): void
    {
        $breakers = $this->app->make(Breakers::class);
        $this->expectException(InvalidArgumentException::class);
        new ServiceClient(
            $this->app->make(HttpFactory::class),
            Signer::fromConfig('web-1', self::TG_KEY_HEX, Signer::TG_ALGORITHM),
            new RequestId,
            $this->app->make(Metrics::class),
            $breakers->pay,
            new Deadline,
            new TraceContext,
            $this->app->make(Spans::class),
            self::PAY,
        );
    }

    public function test_paused_answers_are_domain_refusals_and_do_not_trip_the_breaker(): void
    {
        $this->pay('POST /orders', Http::response(['error' => ['code' => 'payments_paused', 'message' => 'x']], 503, ['Retry-After' => '30']));
        for ($i = 0; $i < 25; $i++) {
            try {
                $this->app->make(PayClient::class)->createOrder($this->actor(), 'rich', 'stars', null, null, false, str_repeat('k', 43), 'en');
                $this->fail('created an order while paused');
            } catch (ServiceRefusal $refusal) {
                $this->assertSame('payments_paused', $refusal->error);
                $this->assertSame(503, $refusal->status);
            }
        }
        $this->assertSame(CircuitBreaker::CLOSED, $this->app->make(Breakers::class)->pay->state());
    }

    public function test_gets_are_retried_once_posts_never_and_redirects_are_not_followed(): void
    {
        $this->pay('GET /account', Http::sequence()->push('', 502)->push(PayFixtures::account()));
        $this->app->make(PayClient::class)->account($this->actor());
        $this->assertCount(2, $this->serviceRequests('pay', 'GET /account'));
        $this->pay('POST /orders/'.PayFixtures::REF.'/cancel', Http::response('', 502));
        $this->assertUnavailable('status', fn (): mixed => $this->app->make(PayClient::class)->cancelOrder($this->actor(), PayFixtures::REF));
        $this->assertCount(1, $this->serviceRequests('pay', 'POST /orders/'.PayFixtures::REF.'/cancel'));
        $this->tg('GET /status', Http::response('', 302, ['Location' => 'http://169.254.169.254/']));
        $this->assertUnavailable('status', fn (): mixed => $this->app->make(TgClient::class)->status($this->actor()));
        $this->assertCount(1, $this->serviceRequests('tg', 'GET /status'));
    }

    public function test_unauthorised_oversized_and_malformed_answers_fail_closed(): void
    {
        $this->pay('GET /account', Http::response(['error' => ['code' => 'unauthorized', 'message' => 'x']], 401));
        $this->assertUnavailable('unauthorized', fn (): mixed => $this->app->make(PayClient::class)->account($this->actor()));
        $this->pay('GET /account', Http::response(str_repeat('x', 10), 200, ['Content-Type' => 'text/plain']));
        $this->assertUnavailable('malformed', fn (): mixed => $this->app->make(PayClient::class)->account($this->actor()));
        $this->pay('GET /account', Http::response(str_repeat(' ', ServiceClient::MAX_RESPONSE_BYTES + 1), 200, ['Content-Type' => 'application/json']));
        $this->assertUnavailable('oversized', fn (): mixed => $this->app->make(PayClient::class)->account($this->actor()));
        $this->pay('GET /account', Http::response('', 204));
        $this->assertUnavailable('status', fn (): mixed => $this->app->make(PayClient::class)->account($this->actor()));
        $this->pay('GET /account', Http::response(['error' => ['code' => 'teapot', 'message' => 'x']], 418));
        $this->assertUnavailable('status', fn (): mixed => $this->app->make(PayClient::class)->account($this->actor()));
    }

    public function test_requests_above_the_service_body_cap_are_never_sent(): void
    {
        $client = AppServiceProvider::serviceClient($this->app, 'tg', Signer::TG_ALGORITHM, 'DOXLAND_TG_HMAC_KEY');
        $this->expectException(InvalidArgumentException::class);
        $client->post('/links/widget', ['fields' => ['x' => str_repeat('a', ServiceClient::MAX_REQUEST_BYTES)]], $this->actor());
    }

    public function test_the_breaker_opens_per_service_and_metrics_expose_every_breaker(): void
    {
        $this->tg('GET /status', Http::response('', 500));
        for ($i = 0; $i < 20; $i++) {
            try {
                $this->app->make(TgClient::class)->status($this->actor());
            } catch (TgUnavailable) {
            }
        }
        $calls = count($this->serviceRequests('tg', 'GET /status'));
        $this->assertSame(CircuitBreaker::OPEN, $this->app->make(Breakers::class)->tg->state());
        $this->assertSame(CircuitBreaker::CLOSED, $this->app->make(Breakers::class)->pay->state());
        $this->assertUnavailable('breaker_open', fn (): mixed => $this->app->make(TgClient::class)->status($this->actor()));
        $this->assertCount($calls, $this->serviceRequests('tg', 'GET /status'));
        $metrics = (string) $this->get('/_internal/metrics')->assertOk()->getContent();
        $this->assertStringContainsString('doxland_web_tg_breaker_state{state="open"} 1', $metrics);
        $this->assertStringContainsString('doxland_web_pay_breaker_state{state="closed"} 1', $metrics);
        $this->assertStringContainsString('doxland_web_core_breaker_state{state="closed"} 1', $metrics);
    }

    /** @param \Closure(): mixed $call */
    private function assertMisconfigured(string $variable, \Closure $call): void
    {
        try {
            $call();
            $this->fail('accepted a misconfiguration of '.$variable);
        } catch (MisconfiguredService $exception) {
            $this->assertSame($variable, $exception->variable);
        }
    }

    /** @param \Closure(): mixed $call */
    private function assertUnavailable(string $reason, \Closure $call): void
    {
        try {
            $call();
            $this->fail('expected the service to be unavailable ('.$reason.')');
        } catch (PayUnavailable|TgUnavailable $exception) {
            $this->assertSame($reason, $exception->reason);
        }
    }
}
