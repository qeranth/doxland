<?php

declare(strict_types=1);

namespace Tests\Feature\Onion;

use App\Auth\WebAuthn\RelyingParty;
use App\Http\Controllers\Account\TelegramController;
use App\Http\Middleware\SecurityHeaders;
use App\Http\Middleware\VerifyCsrfToken;
use App\Support\Onion;
use App\Support\Prefs\Themes;
use App\View\Passkeys;
use Illuminate\Http\Client\Factory;
use Illuminate\Http\Middleware\TrustHosts;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\Http;
use Illuminate\Testing\TestResponse;
use Symfony\Component\HttpFoundation\Exception\SuspiciousOperationException;
use Symfony\Component\HttpFoundation\Response;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class OnionOriginTest extends TestCase
{
    use FakesCore;

    private const HOST = 'qaul2ny2abpwd2zlvy7tgk7ncaxr6cxghr6mvhsvg3epkzkxc5brmcyd.onion';

    private const ORIGIN = 'http://'.self::HOST;

    private const CIRCUIT = 'fc00:dead:beef:4dad::1:2';

    private const ID = 'Ab3dE5gH9jK1';

    protected function setUp(): void
    {
        parent::setUp();
        Request::setTrustedHosts([]);
        config(['doxland.onion.host' => self::HOST]);
        $this->core('GET /feed/home', Http::response(['pinned' => [], 'recent' => []]));
    }

    protected function tearDown(): void
    {
        Request::setTrustedHosts([]);
        parent::tearDown();
    }

    /**
     * @param  array<string, string>  $headers
     * @param  array<string, mixed>  $data
     * @return TestResponse<Response>
     */
    private function viaOnion(string $method, string $path, array $headers = [], array $data = []): TestResponse
    {
        $this->withHeaders(['X-Forwarded-Host' => self::HOST, 'X-Forwarded-For' => self::CIRCUIT, ...$headers]);

        return $method === 'POST' ? $this->post($path, $data) : $this->get($path);
    }

    /** @param TestResponse<Response> $response */
    private static function body(TestResponse $response): string
    {
        return (string) $response->getContent();
    }

    private static function assertOnlyOnion(string $body): void
    {
        self::assertStringNotContainsString('127.0.0.1', $body);
        preg_match_all('#\b(?:href|src|content|action|srcset)="([a-z][a-z0-9+.-]*:[^"]*)"#i', $body, $found);
        self::assertNotSame([], $found[1]);
        foreach ($found[1] as $url) {
            self::assertTrue(str_starts_with($url, self::ORIGIN.'/') || $url === self::ORIGIN || str_starts_with($url, 'https://t.me/'), $url);
        }
    }

    /** @param array<string, string|null> $headers */
    private function server(array $headers): void
    {
        $this->flushHeaders();
        foreach ($headers as $name => $value) {
            if ($value !== null) {
                $this->withHeader($name, $value);
            }
        }
    }

    public function test_an_onion_request_switches_the_origin_of_that_request(): void
    {
        $response = $this->viaOnion('GET', '/rules')->assertOk();
        $this->assertTrue(Onion::via($this->app->make('request')));
        $this->assertSame(self::ORIGIN, config('app.url'));
        $this->assertFalse(config('session.secure'));
        $this->assertSame('doxland_session', config('session.cookie'));
        $this->assertSame(self::ORIGIN.'/rules', url('/rules'));
        $this->assertSame(self::ORIGIN.'/onion', route('onion'));
        $this->assertSame(self::CIRCUIT, $this->app->make('request')->ip());
        $html = self::body($response);
        self::assertOnlyOnion($html);
        $this->assertStringContainsString('<meta property="og:image" content="'.self::ORIGIN.'/og/default.png">', $html);
        $this->assertStringContainsString('href="'.self::ORIGIN.'/onion"', $html);
        $this->assertSame(self::ORIGIN, VerifyCsrfToken::origin(config()->string('app.url')));
        $addresses = [];
        foreach ($this->app->make(Factory::class)->recorded() as [$request]) {
            $addresses[] = self::header($request, 'X-Doxland-Client-Ip');
        }
        $this->assertNotSame([], $addresses);
        $this->assertSame([self::CIRCUIT], array_values(array_unique($addresses)));
    }

    public function test_the_host_may_carry_port_80_and_any_case(): void
    {
        $this->viaOnion('GET', '/rules', ['X-Forwarded-Host' => mb_strtoupper(self::HOST).':80'])->assertOk();
        $this->assertTrue(Onion::via($this->app->make('request')));
        $this->assertSame(self::ORIGIN.'/rules', url('/rules'));
    }

    public function test_the_origin_and_the_circuit_range_bind_each_other(): void
    {
        $refused = [
            ['X-Forwarded-Host' => self::HOST, 'X-Forwarded-For' => null],
            ['X-Forwarded-Host' => self::HOST, 'X-Forwarded-For' => '203.0.113.9'],
            ['X-Forwarded-Host' => self::HOST, 'X-Forwarded-For' => self::CIRCUIT.', '.self::CIRCUIT],
            ['X-Forwarded-Host' => self::HOST, 'X-Forwarded-For' => '203.0.113.9, '.self::CIRCUIT],
            ['X-Forwarded-Host' => self::HOST, 'X-Forwarded-For' => 'fc00:dead:beef:4dad:0:1:2:3'],
            ['X-Forwarded-Host' => self::HOST, 'X-Forwarded-For' => self::CIRCUIT.'%eth0'],
            ['X-Forwarded-Host' => self::HOST, 'X-Forwarded-For' => ' '.self::CIRCUIT],
            ['X-Forwarded-Host' => null, 'X-Forwarded-For' => self::CIRCUIT],
            ['X-Forwarded-Host' => '127.0.0.1', 'X-Forwarded-For' => self::CIRCUIT],
            ['X-Forwarded-Host' => self::HOST.', '.self::HOST, 'X-Forwarded-For' => self::CIRCUIT],
            ['X-Forwarded-Host' => self::HOST.':8080', 'X-Forwarded-For' => self::CIRCUIT],
            ['X-Forwarded-Host' => 'www.'.self::HOST, 'X-Forwarded-For' => self::CIRCUIT],
            ['X-Forwarded-Host' => 'doxlandyji6sncuairnf7jtasotsv2w7kh77xukacmjm2oit4ac6bbad.onion', 'X-Forwarded-For' => self::CIRCUIT],
        ];
        foreach ($refused as $headers) {
            $this->server($headers);
            $refusal = $this->get('/rules')->assertStatus(400)
                ->assertHeader('Content-Type', 'text/plain; charset=utf-8')
                ->assertHeader('Content-Security-Policy', SecurityHeaders::PLAIN_POLICY)
                ->assertHeader('Cache-Control', 'no-store, private')
                ->assertHeaderMissing('Set-Cookie');
            $this->assertSame("bad request\n", self::body($refusal));
            $this->assertNotSame(self::ORIGIN, config('app.url'), (string) json_encode($headers));
        }
        $this->assertCount(0, $this->app->make(Factory::class)->recorded());
    }

    public function test_an_untrusted_peer_cannot_claim_the_onion(): void
    {
        $this->withServerVariables(['REMOTE_ADDR' => '10.0.0.7']);
        $html = self::body($this->viaOnion('GET', '/rules')->assertOk());
        $this->assertFalse(Onion::via($this->app->make('request')));
        $this->assertStringNotContainsString(self::ORIGIN.'/rules', $html);
        $this->assertSame('10.0.0.7', $this->app->make('request')->ip());
    }

    public function test_without_an_onion_host_circuit_clients_are_refused_and_nothing_switches(): void
    {
        config(['doxland.onion.host' => null]);
        $this->viaOnion('GET', '/rules')->assertStatus(400);
        $this->server(['X-Forwarded-For' => self::CIRCUIT]);
        $this->get('/rules')->assertStatus(400);
        $this->server(['X-Forwarded-Host' => self::HOST, 'X-Forwarded-For' => '203.0.113.9']);
        $this->get('/rules')->assertOk();
        $this->assertNotSame(self::ORIGIN, config('app.url'));
        $this->get('/onion')->assertNotFound();
    }

    public function test_a_misconfigured_onion_host_refuses_to_serve(): void
    {
        config(['doxland.onion.host' => 'qaul2ny2abpwd2zlvy7tgk7ncaxr6cxghr6mvhsvg3epkzkxc5brmcye.onion']);
        $this->get('/rules')->assertStatus(503);
    }

    public function test_the_onion_page_on_the_clearnet(): void
    {
        $this->get('/onion')->assertOk()->assertViewIs('pages.onion')->assertViewHasAll([
            'onionHost' => self::HOST,
            'onionUrl' => self::ORIGIN.'/',
            'viaOnion' => false,
            'clearHost' => '127.0.0.1',
        ]);
    }

    public function test_the_onion_page_on_the_onion(): void
    {
        $response = $this->viaOnion('GET', '/onion')->assertOk()->assertViewHasAll([
            'onionHost' => self::HOST,
            'onionUrl' => self::ORIGIN.'/',
            'viaOnion' => true,
            'clearHost' => '127.0.0.1',
        ]);
        $this->assertStringNotContainsString('href="'.self::ORIGIN.'/"', self::body($response));
        $this->assertStringContainsString('127.0.0.1', self::body($response));
    }

    public function test_the_verify_page_shows_the_onion_host(): void
    {
        $this->get('/verify')->assertOk()->assertSee('<code class="wrap-any" dir="ltr">'.self::HOST.'</code>', false);
    }

    public function test_the_verify_page_has_no_onion_row_without_a_host(): void
    {
        config(['doxland.onion.host' => null]);
        $this->assertStringNotContainsString(self::HOST, self::body($this->get('/verify')->assertOk()));
    }

    public function test_paste_pages_put_canonical_and_open_graph_urls_on_the_onion(): void
    {
        $text = "def f():\n    return 1\n";
        $this->core('GET /pastes/'.self::ID.'/comments', Http::response(['items' => [], 'next' => null]));
        $this->core('GET /pastes/'.self::ID.'/view', Http::response(['paste' => self::paste(), 'viewer' => self::viewer(), 'content' => self::documentContent(self::codeDocument($text))]));
        $this->viaOnion('GET', '/p/'.self::ID.'/as/code')->assertStatus(301)->assertHeader('Location', self::ORIGIN.'/p/'.self::ID);
        $this->core('GET /pastes/'.self::ID.'/view', Http::response(['paste' => self::paste(['discoverable' => true]), 'viewer' => self::viewer(), 'content' => self::documentContent(self::textDocument($text, ['view' => 'text']))]));
        $html = self::body($this->viaOnion('GET', '/p/'.self::ID.'/as/text')->assertOk());
        $this->assertStringContainsString('<link rel="canonical" href="'.self::ORIGIN.'/p/'.self::ID.'">', $html);
        $this->assertStringContainsString('<meta property="og:image" content="'.self::ORIGIN.'/og/p/'.self::ID.'.png">', $html);
        self::assertOnlyOnion($html);
    }

    public function test_feeds_and_embeds_link_to_the_onion(): void
    {
        $this->core('GET /archive', Http::response(['items' => [self::paste()], 'next' => null]));
        $xml = self::body($this->viaOnion('GET', '/feed/recent.atom')->assertOk());
        $this->assertStringContainsString('<link rel="alternate" type="text/html" href="'.self::ORIGIN.'/p/'.self::ID.'"/>', $xml);
        $this->assertStringNotContainsString('127.0.0.1', $xml);
        $this->core('GET /pastes/'.self::ID.'/embed', Http::response(['paste' => self::paste(), 'content' => self::highlighted([[['tx', 'x']]]), 'truncated' => false]));
        $embed = self::body($this->viaOnion('GET', '/p/'.self::ID.'/embed')->assertOk());
        $this->assertStringContainsString(self::ORIGIN.'/p/'.self::ID, $embed);
        $this->assertStringNotContainsString('127.0.0.1', $embed);
    }

    public function test_redirects_stay_on_the_onion(): void
    {
        $this->viaOnion('POST', '/prefs/theme', [], ['theme' => 'green', 'return_to' => '/archive'])
            ->assertStatus(303)
            ->assertHeader('Location', self::ORIGIN.'/archive');
        $this->viaOnion('POST', '/search', [], ['q' => 'hello'])->assertStatus(303)->assertHeader('Location', self::ORIGIN.'/search/hello');
    }

    public function test_cookies_on_the_onion_are_unprefixed_and_not_secure(): void
    {
        config(['session.secure' => true, 'session.cookie' => '__Host-doxland_session']);
        $response = $this->viaOnion('POST', '/prefs/theme', [], ['theme' => 'green', 'return_to' => '/archive'])->assertStatus(303);
        $cookies = [];
        foreach ($response->headers->getCookies() as $cookie) {
            $cookies[$cookie->getName()] = $cookie;
        }
        $this->assertArrayHasKey(Themes::cookieName(false), $cookies);
        $this->assertArrayNotHasKey(Themes::cookieName(true), $cookies);
        foreach ($cookies as $name => $cookie) {
            $this->assertStringStartsNotWith('__Host-', $name);
            $this->assertFalse($cookie->isSecure(), $name);
            $this->assertTrue($cookie->isHttpOnly(), $name);
            $this->assertSame('lax', $cookie->getSameSite(), $name);
            $this->assertNull($cookie->getDomain(), $name);
        }
        $this->assertSame('doxland_session', $this->app->make('session.store')->getName());
        $this->assertFalse($this->app->make('cookie')->make('probe', '1')->isSecure());
        $login = $this->viaOnion('GET', '/login')->assertOk();
        $names = array_map(static fn ($cookie): string => $cookie->getName(), $login->headers->getCookies());
        $this->assertNotContains('__Host-doxland_session', $names);
    }

    public function test_cookies_on_the_clearnet_keep_their_prefix(): void
    {
        config(['session.secure' => true, 'session.cookie' => '__Host-doxland_session']);
        $response = $this->post('/prefs/theme', ['theme' => 'green', 'return_to' => '/archive'])->assertStatus(303);
        $cookie = null;
        foreach ($response->headers->getCookies() as $candidate) {
            if ($candidate->getName() === Themes::cookieName(true)) {
                $cookie = $candidate;
            }
        }
        $this->assertNotNull($cookie);
        $this->assertTrue($cookie->isSecure());
        $this->assertSame('__Host-doxland_session', $this->app->make('session.store')->getName());
    }

    public function test_csrf_accepts_the_onion_origin_and_refuses_the_clearnet_one_there(): void
    {
        $this->app->detectEnvironment(static fn (): string => 'qa');
        $html = self::body($this->viaOnion('GET', '/rules')->assertOk());
        $this->assertSame(1, preg_match('#action="'.preg_quote(self::ORIGIN, '#').'/prefs/theme" data-theme-form><input type="hidden" name="_token" value="([A-Za-z0-9_-]+)"#', $html, $form));
        $post = ['theme' => 'green', 'return_to' => '/archive', '_token' => $form[1] ?? ''];
        $this->viaOnion('POST', '/prefs/theme', ['Origin' => 'http://127.0.0.1', 'Sec-Fetch-Site' => 'same-origin'], $post)->assertStatus(419);
        $this->viaOnion('POST', '/prefs/theme', ['Origin' => self::ORIGIN, 'Sec-Fetch-Site' => 'same-origin'], $post)
            ->assertStatus(303)
            ->assertHeader('Location', self::ORIGIN.'/archive');
    }

    public function test_production_sends_no_hsts_and_no_upgrade_on_the_onion(): void
    {
        $this->app->detectEnvironment(static fn (): string => 'production');
        $response = $this->viaOnion('GET', '/')->assertOk();
        $response->assertHeaderMissing('Strict-Transport-Security');
        $policy = (string) $response->headers->get('Content-Security-Policy');
        $this->assertStringNotContainsString('upgrade-insecure-requests', $policy);
        $this->assertStringContainsString("require-trusted-types-for 'script'", $policy);
        $this->assertSame(SecurityHeaders::shellPolicy(self::nonce($policy), false), $policy);
        $this->core('GET /pastes/'.self::ID.'/embed', Http::response(['paste' => self::paste(), 'content' => self::highlighted([[['tx', 'x']]]), 'truncated' => false]));
        $embed = $this->viaOnion('GET', '/p/'.self::ID.'/embed')->assertOk();
        $embed->assertHeader('Content-Security-Policy', SecurityHeaders::embedPolicy(false));
        $embed->assertHeaderMissing('Strict-Transport-Security');
    }

    public function test_production_keeps_hsts_and_upgrade_on_the_clearnet(): void
    {
        $this->app->detectEnvironment(static fn (): string => 'production');
        $response = $this->get('/')->assertOk();
        $response->assertHeader('Strict-Transport-Security', 'max-age=63072000; includeSubDomains; preload');
        $this->assertStringEndsWith('; upgrade-insecure-requests', (string) $response->headers->get('Content-Security-Policy'));
    }

    public function test_passkeys_and_the_telegram_widget_are_off_on_the_onion(): void
    {
        config(['app.url' => 'https://doxland.test', 'doxland.tg.login_widget' => true, 'doxland.tg.bot_id' => '123456789']);
        $this->assertTrue(RelyingParty::available());
        $this->assertTrue(Passkeys::offered());
        $this->assertNotNull(TelegramController::widgetUrl());
        $this->viaOnion('GET', '/rules')->assertOk();
        $this->assertFalse(RelyingParty::available());
        $this->assertFalse(Passkeys::offered());
        $this->assertNull(TelegramController::widgetUrl());
    }

    public function test_trusted_hosts_are_exactly_the_clearnet_and_the_onion_host(): void
    {
        $this->assertSame(['^127\.0\.0\.1$', '^'.preg_quote(self::HOST).'$'], $this->app->make(TrustHosts::class)->hosts());
        config(['doxland.onion.host' => null, 'doxland.onion.clear' => 'https://doxland.test']);
        $this->assertSame(['^doxland\.test$'], $this->app->make(TrustHosts::class)->hosts());
        config(['doxland.onion.host' => self::HOST]);
        Request::setTrustedHosts(Onion::trustedHosts());
        foreach (['doxland.test', 'DOXLAND.TEST', self::HOST, self::HOST.':80'] as $host) {
            $this->assertNotSame('', Request::create('http://'.$host.'/')->getHost(), $host);
        }
        foreach (['evil.test', 'www.doxland.test', 'doxland.test.evil.test', 'x'.self::HOST, 'www.'.self::HOST, '127.0.0.1'] as $host) {
            try {
                Request::create('http://'.$host.'/')->getHost();
                $this->fail('trusted '.$host);
            } catch (SuspiciousOperationException) {
                $this->addToAssertionCount(1);
            }
        }
    }

    private static function nonce(string $policy): string
    {
        preg_match("/'nonce-([A-Za-z0-9+\\/]{22}==)'/", $policy, $match);

        return $match[1] ?? '';
    }
}
