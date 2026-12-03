<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use App\Http\Middleware\SecurityHeaders;
use Illuminate\Support\Facades\Http;
use Illuminate\Testing\TestResponse;
use Symfony\Component\HttpFoundation\Response;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class SecurityHeadersTest extends TestCase
{
    use FakesCore;

    private string $publicPath = '';

    protected function setUp(): void
    {
        parent::setUp();
        $this->core('GET /feed/home', Http::response(['pinned' => [], 'recent' => []]));
    }

    protected function tearDown(): void
    {
        if ($this->publicPath !== '') {
            @unlink($this->publicPath.'/build/manifest.json');
            @rmdir($this->publicPath.'/build');
            @rmdir($this->publicPath);
        }
        parent::tearDown();
    }

    private function useFakeManifest(): void
    {
        $this->withVite();
        $this->publicPath = sys_get_temp_dir().'/doxland-web-test-'.bin2hex(random_bytes(6));
        mkdir($this->publicPath.'/build', 0700, true);
        $entries = [];
        foreach (['resources/css/doxland.css' => 'assets/doxland.css', 'resources/ts/entries/common.ts' => 'assets/common.js', 'resources/ts/entries/paste-view.ts' => 'assets/paste-view.js'] as $src => $file) {
            $entries[$src] = ['file' => $file, 'src' => $src, 'isEntry' => true];
        }
        file_put_contents($this->publicPath.'/build/manifest.json', json_encode($entries, JSON_THROW_ON_ERROR));
        $this->app->usePublicPath($this->publicPath);
    }

    /** @param TestResponse<Response> $response */
    private static function nonce(TestResponse $response): string
    {
        $csp = (string) $response->headers->get('Content-Security-Policy');
        preg_match("/'nonce-([A-Za-z0-9+\\/]{22}==)'/", $csp, $match);

        return $match[1] ?? '';
    }

    public function test_html_pages_carry_every_spec_header(): void
    {
        $response = $this->get('/tos');
        $response->assertOk();
        $nonce = self::nonce($response);
        $this->assertNotSame('', $nonce);
        $this->assertSame(SecurityHeaders::shellPolicy($nonce, false), $response->headers->get('Content-Security-Policy'));
        $this->assertSame(
            "default-src 'none'; script-src 'nonce-".$nonce."' 'strict-dynamic' 'wasm-unsafe-eval'; style-src 'self'; font-src 'self'; img-src 'self' blob:; connect-src 'self'; worker-src 'self' blob:; form-action 'self'; frame-ancestors 'none'; base-uri 'none'; object-src 'none'; manifest-src 'self'; require-trusted-types-for 'script'; trusted-types doxland doxland-nav",
            $response->headers->get('Content-Security-Policy'),
        );
        $this->assertSame('text/html; charset=UTF-8', $response->headers->get('Content-Type'));
        $this->assertSame('no-cache, private', $response->headers->get('Cache-Control'));
        $this->assertMatchesRegularExpression('#\AW/"[A-Za-z0-9_-]{32}"\z#', (string) $response->headers->get('ETag'));
        $this->assertSame('nosniff', $response->headers->get('X-Content-Type-Options'));
        $this->assertSame('no-referrer', $response->headers->get('Referrer-Policy'));
        $this->assertSame('DENY', $response->headers->get('X-Frame-Options'));
        $this->assertSame('same-origin', $response->headers->get('Cross-Origin-Opener-Policy'));
        $this->assertSame('same-origin', $response->headers->get('Cross-Origin-Resource-Policy'));
        $this->assertSame(SecurityHeaders::PERMISSIONS_POLICY, $response->headers->get('Permissions-Policy'));
        $this->assertFalse($response->headers->has('Strict-Transport-Security'));
        $this->assertFalse($response->headers->has('X-Powered-By'));
        $this->assertFalse($response->headers->has('Access-Control-Allow-Origin'));
        $this->assertMatchesRegularExpression('/\A[0-9a-f]{32}\z/', (string) $response->headers->get('X-Request-Id'));
        foreach ($response->headers->getCookies() as $cookie) {
            $this->assertNotSame('XSRF-TOKEN', $cookie->getName());
        }
    }

    public function test_every_shell_page_sends_the_one_shell_policy(): void
    {
        foreach (['/', '/new', '/login', '/register', '/browse', '/search', '/tos', '/privacy', '/rules', '/keyboard'] as $path) {
            $response = $this->get($path)->assertOk();
            $nonce = self::nonce($response);
            $policy = (string) $response->headers->get('Content-Security-Policy');
            $this->assertSame(SecurityHeaders::shellPolicy($nonce, false), $policy, $path);
            $this->assertStringContainsString("script-src 'nonce-".$nonce."' 'strict-dynamic' 'wasm-unsafe-eval';", $policy, $path);
            $this->assertStringContainsString('trusted-types doxland doxland-nav', $policy, $path);
            $this->assertStringNotContainsString("'unsafe-eval'", $policy, $path);
            $this->assertStringNotContainsString("'unsafe-inline'", $policy, $path);
        }
        $missing = $this->get('/no/such/page')->assertNotFound();
        $this->assertSame(SecurityHeaders::shellPolicy(self::nonce($missing), false), $missing->headers->get('Content-Security-Policy'));
    }

    public function test_nonce_is_fresh_per_response_and_on_every_script_tag(): void
    {
        $this->useFakeManifest();
        $first = $this->get('/');
        $second = $this->get('/');
        $nonce = self::nonce($first);
        $this->assertNotSame($nonce, self::nonce($second));
        $html = (string) $first->getContent();
        preg_match_all('/<script\b[^>]*>/', $html, $scripts);
        $this->assertNotEmpty($scripts[0]);
        foreach ($scripts[0] as $tag) {
            $this->assertStringContainsString('nonce="'.$nonce.'"', $tag);
        }
        preg_match_all('/<link rel="modulepreload"[^>]*>/', $html, $preloads);
        foreach ($preloads[0] as $tag) {
            $this->assertStringContainsString('nonce="'.$nonce.'"', $tag);
        }
        $this->assertDoesNotMatchRegularExpression('/\son[a-z]+=/i', $html);
        $this->assertStringNotContainsString('style=', $html);
        $this->assertStringNotContainsString('javascript:', $html);
    }

    public function test_production_adds_hsts_and_upgrade_insecure_requests(): void
    {
        $this->app->detectEnvironment(static fn (): string => 'production');
        $response = $this->get('/');
        $this->assertSame('max-age=63072000; includeSubDomains; preload', $response->headers->get('Strict-Transport-Security'));
        $this->assertStringEndsWith('; upgrade-insecure-requests', (string) $response->headers->get('Content-Security-Policy'));
    }

    public function test_request_id_is_taken_only_when_well_formed(): void
    {
        $this->withHeader('X-Request-Id', 'edge-abcdef012345')->get('/')->assertHeader('X-Request-Id', 'edge-abcdef012345');
        $this->assertSame('edge-abcdef012345', $this->coreRequests('GET /feed/home')[0]->header('X-Request-Id')[0]);
        $bad = $this->withHeader('X-Request-Id', 'x')->get('/');
        $this->assertMatchesRegularExpression('/\A[0-9a-f]{32}\z/', (string) $bad->headers->get('X-Request-Id'));
    }

    public function test_error_pages_and_redirects_carry_headers_too(): void
    {
        $missing = $this->get('/no/such/page');
        $missing->assertNotFound();
        $this->assertStringStartsWith("default-src 'none'; script-src 'nonce-", (string) $missing->headers->get('Content-Security-Policy'));
        $missing->assertHeader('Cache-Control', 'no-store, private');

        $redirect = $this->get('/archive?x=1');
        $redirect->assertStatus(301);
        $redirect->assertHeader('X-Frame-Options', 'DENY');
    }

    public function test_internal_metrics_are_loopback_only(): void
    {
        $this->get('/_internal/metrics', ['X-Forwarded-For' => '203.0.113.7'])->assertNotFound();
        $this->call('GET', '/_internal/metrics', [], [], [], ['REMOTE_ADDR' => '10.0.0.5'])->assertNotFound();
        $response = $this->call('GET', '/_internal/metrics', [], [], [], ['REMOTE_ADDR' => '127.0.0.1']);
        $response->assertOk();
        $this->assertStringStartsWith('text/plain', (string) $response->headers->get('Content-Type'));
        $this->assertStringContainsString('# TYPE doxland_web_csrf_failures_total counter', (string) $response->getContent());
        $this->assertSame("default-src 'none'; frame-ancestors 'none'", $response->headers->get('Content-Security-Policy'));
    }
}
