<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Http\Middleware\MaskTokens;
use App\Http\Middleware\PageCache;
use App\Seal\EpochSeals;
use App\Seal\Purpose;
use App\Support\CodePrefs;
use App\Support\CsrfTokens;
use App\Support\MaskedTokens;
use App\Support\Prefs\Themes;
use Illuminate\Http\Request;
use Illuminate\Http\Response as HtmlResponse;
use Illuminate\Log\Events\MessageLogged;
use Illuminate\Routing\RouteCollection;
use Illuminate\Routing\Router;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Log;
use Illuminate\Support\Facades\Route;
use Illuminate\Support\Sleep;
use Illuminate\Testing\TestResponse;
use Symfony\Component\HttpFoundation\Response;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class PageCacheTest extends TestCase
{
    use FakesCore;

    private const ORIGIN = 'http://127.0.0.1';

    protected function setUp(): void
    {
        parent::setUp();
        $this->core('GET /feed/home', Http::response(['pinned' => [], 'recent' => [self::paste()]]));
        $this->core('GET /archive', Http::response(['items' => [self::paste()], 'next' => null]));
    }

    /** @param array<string, mixed> $entry */
    private function sealedEntry(string $key, array $entry): string
    {
        return app(EpochSeals::class)->seal(Purpose::Cache, $key, json_encode($entry, JSON_THROW_ON_ERROR));
    }

    /** @param TestResponse<Response> $response */
    private static function nonce(TestResponse $response): string
    {
        preg_match("/'nonce-([A-Za-z0-9+\\/]{22}==)'/", (string) $response->headers->get('Content-Security-Policy'), $match);

        return $match[1] ?? '';
    }

    public function test_guest_forms_bind_under_cached_routes_and_trusted_hosts(): void
    {
        $router = $this->app->make(Router::class);
        $routes = $router->getRoutes();
        $this->assertInstanceOf(RouteCollection::class, $routes);
        $router->setCompiledRoutes($routes->compile());
        Request::setTrustedHosts(['^(.+\\.)?127\\.0\\.0\\.1$']);
        try {
            $rendered = $this->get('/archive')->assertOk();
            $cached = $this->get('/archive')->assertOk();
        } finally {
            Request::setTrustedHosts([]);
        }
        $this->assertCount(1, $this->coreRequests('GET /archive'));
        foreach ([$rendered, $cached] as $response) {
            $this->assertStringNotContainsString(MaskTokens::MARKER, (string) $response->getContent());
        }
    }

    public function test_anonymous_pages_are_served_from_the_cache_with_fresh_headers_and_nonces(): void
    {
        $first = $this->get('/archive')->assertOk();
        $second = $this->get('/archive')->assertOk();
        $this->assertCount(1, $this->coreRequests('GET /archive'));

        foreach ([$first, $second] as $response) {
            $nonce = self::nonce($response);
            $this->assertNotSame('', $nonce);
            $this->assertStringContainsString('nonce="'.$nonce.'"', (string) $response->getContent());
            $this->assertStringNotContainsString(PageCache::PLACEHOLDER, (string) $response->getContent());
            $this->assertSame([], $response->headers->getCookies());
            $this->assertSame('no-cache, private', $response->headers->get('Cache-Control'));
            $this->assertSame('en', $response->headers->get('Content-Language'));
            $vary = implode(',', $response->headers->all('vary'));
            $this->assertStringContainsString('Accept-Language', $vary);
            $this->assertStringContainsString('Cookie', $vary);
        }
        $this->assertNotSame(self::nonce($first), self::nonce($second));
        $this->assertNotSame($first->headers->get('X-Request-Id'), $second->headers->get('X-Request-Id'));
        $this->assertSame($first->headers->get('ETag'), $second->headers->get('ETag'));
        $this->assertSame(
            self::withoutTokens(str_replace(self::nonce($first), 'N', (string) $first->getContent())),
            self::withoutTokens(str_replace(self::nonce($second), 'N', (string) $second->getContent())),
        );
    }

    public function test_a_cached_guest_page_binds_fresh_form_tokens_on_every_hit_and_stores_none(): void
    {
        $this->app->detectEnvironment(static fn (): string => 'qa');
        $csrf = $this->app->make(CsrfTokens::class);
        $seen = [];
        $first = $this->get('/archive')->assertOk();
        $responses = [$first, $this->get('/archive')->assertOk(), $this->get('/archive')->assertOk()];
        $this->assertCount(1, $this->coreRequests('GET /archive'));
        foreach ($responses as $response) {
            $html = (string) $response->getContent();
            $this->assertSame($first->headers->get('ETag'), $response->headers->get('ETag'));
            $this->assertStringNotContainsString(MaskTokens::MARKER, $html);
            $this->assertSame(1, preg_match('#<meta name="csrf-token" content="([A-Za-z0-9_-]+)">#', $html, $meta));
            $this->assertSame(2, preg_match_all('#<form method="post" action="http://127\.0\.0\.1/prefs/theme" data-theme-form><input type="hidden" name="_token" value="([A-Za-z0-9_-]+)"#', $html, $forms));
            $this->assertTrue($csrf->valid((string) MaskedTokens::unmask($meta[1] ?? ''), CsrfTokens::CLIENT));
            foreach ($forms[1] as $token) {
                $this->assertTrue($csrf->valid((string) MaskedTokens::unmask($token), 'prefs.theme'));
                $this->assertFalse($csrf->valid((string) MaskedTokens::unmask($token), CsrfTokens::CLIENT));
                $this->assertNotContains($token, $seen);
                $seen[] = $token;
            }
        }
        $key = PageCache::key('archive', '/archive', 'en', CodePrefs::defaults(), 'classic', true, self::ORIGIN);
        $stored = Cache::get($key);
        $this->assertIsString($stored);
        $opened = app(EpochSeals::class)->open(Purpose::Cache, $key, $stored);
        $this->assertIsString($opened);
        $entry = PageCache::entry(json_decode($opened, true, 8, JSON_THROW_ON_ERROR));
        $this->assertNotNull($entry);
        $this->assertSame(3, mb_substr_count($entry['body'], MaskTokens::MARKER));
        $this->assertSame(0, preg_match('#name="_token" value="[A-Za-z0-9_-]+"#', $entry['body']));

        $last = $responses[2]->getContent();
        preg_match('#action="http://127\.0\.0\.1/prefs/theme" data-theme-form><input type="hidden" name="_token" value="([A-Za-z0-9_-]+)"#', (string) $last, $form);
        $this->withHeaders(['Sec-Fetch-Site' => 'cross-site'])->post('/prefs/theme', ['theme' => 'green', 'return_to' => '/archive', '_token' => $form[1] ?? ''])->assertStatus(419);
        $this->flushHeaders();
        $this->withHeaders(['Sec-Fetch-Site' => 'same-origin'])->post('/prefs/theme', ['theme' => 'green', 'return_to' => '/archive', '_token' => $form[1] ?? ''])
            ->assertStatus(303)->assertRedirect('/archive')->assertCookie(Themes::cookieName(false), 'green', false);
    }

    public function test_guest_sources_are_stored_only_when_every_token_is_a_known_marker(): void
    {
        $this->assertNull(PageCache::cacheableGuestSource(new HtmlResponse('<p>'.PageCache::PLACEHOLDER.'</p>', 200, ['Content-Type' => 'text/html']), '<p>'.PageCache::GUEST_META.'</p>', str_repeat('A', 22).'=='));
        $this->assertNull(PageCache::cacheableGuestSource(new HtmlResponse('<p>x</p>', 200, ['Content-Type' => 'text/html']), '<p data-x="'.MaskTokens::MARKER.'">'.PageCache::GUEST_META.'</p>', str_repeat('A', 22).'=='));
        $this->assertNull(PageCache::cacheableGuestSource(new HtmlResponse('<p>x</p>', 200, ['Content-Type' => 'text/html']), '<p>no marker</p>', str_repeat('A', 22).'=='));
        $this->assertNull(PageCache::cacheableGuestSource(new HtmlResponse('<p>x</p>', 200, ['Content-Type' => 'application/json']), '<p>'.PageCache::GUEST_META.'</p>', str_repeat('A', 22).'=='));
        $this->assertNull(PageCache::cacheableGuestSource(new HtmlResponse('<p>x</p>', 200, ['Content-Type' => 'text/html']), '<p>'.PageCache::GUEST_META.'</p>', 'short'));
        $this->assertSame('<p>'.PageCache::GUEST_FIELD.'</p>', PageCache::cacheableGuestSource(new HtmlResponse('<p>x</p>', 200, ['Content-Type' => 'text/html']), '<p>'.PageCache::GUEST_FIELD.'</p>', str_repeat('A', 22).'=='));
    }

    private static function withoutTokens(string $html): string
    {
        return (string) preg_replace(['#(name="_token" value=")[A-Za-z0-9_-]+"#', '#(<meta name="csrf-token" content=")[A-Za-z0-9_-]+"#'], '$1T"', $html);
    }

    public function test_entries_are_kept_per_locale_and_route(): void
    {
        $this->get('/archive')->assertOk();
        $this->withUnencryptedCookie('doxland_locale', 'tr')->get('/archive')->assertOk()->assertSee('<html lang="tr"', false);
        $this->withUnencryptedCookie('doxland_locale', 'tr')->get('/archive')->assertOk();
        $this->unencryptedCookies = [];
        $this->withHeader('Accept-Language', 'tr')->get('/archive')->assertOk()->assertSee('<html lang="tr"', false);
        $this->flushHeaders();
        $this->get('/archive')->assertOk()->assertSee('<html lang="en"', false);
        $this->assertCount(2, $this->coreRequests('GET /archive'));

        $this->get('/archive/after/AAAAAAAAAAAAAAAAAAAA')->assertOk();
        $this->get('/archive/after/AAAAAAAAAAAAAAAAAAAA')->assertOk();
        $this->assertCount(3, $this->coreRequests('GET /archive'));
    }

    public function test_entries_expire_after_the_route_ttl(): void
    {
        $this->freezeTime();
        $this->get('/archive')->assertOk();
        $this->travel(4)->seconds();
        $this->get('/archive')->assertOk();
        $this->assertCount(1, $this->coreRequests('GET /archive'));
        $this->travel(2)->seconds();
        $this->get('/archive')->assertOk();
        $this->assertCount(2, $this->coreRequests('GET /archive'));
    }

    public function test_the_home_page_carries_a_form_and_is_never_cached(): void
    {
        $this->assertArrayNotHasKey('home', PageCache::ROUTES);
        $this->get('/')->assertOk();
        $this->get('/')->assertOk();
        $this->assertCount(2, $this->coreRequests('POST /pow/challenge'));
        $this->assertCount(1, $this->coreRequests('GET /feed/home'));
        $this->assertCount(1, $this->coreRequests('GET /ranks/limits'));
    }

    public function test_cookies_authorization_and_signed_in_users_bypass_the_cache(): void
    {
        $this->get('/archive')->assertOk();
        $this->withUnencryptedCookie('doxland_session', 'abc')->get('/archive')->assertOk();
        $this->unencryptedCookies = [];
        $this->withUnencryptedCookie('tracker', '1')->get('/archive')->assertOk();
        $this->unencryptedCookies = [];
        $this->withHeader('Authorization', 'Bearer x')->get('/archive')->assertOk();
        $this->flushHeaders();
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user())->get('/archive')->assertOk();
        $this->assertCount(5, $this->coreRequests('GET /archive'));
    }

    public function test_stored_entries_are_sealed_and_bound_to_their_key(): void
    {
        $this->core('GET /archive', Http::response(['items' => [self::paste(['title' => 'canary-title-71Q'])], 'next' => null]));
        $this->get('/archive')->assertOk()->assertSee('canary-title-71Q');
        $key = PageCache::key('archive', '/archive', 'en', CodePrefs::defaults(), 'classic', true, self::ORIGIN);
        $stored = Cache::get($key);
        $this->assertIsString($stored);
        $this->assertMatchesRegularExpression('/\A[0-9]+\.[A-Za-z0-9_-]{100,}\z/', $stored);
        $this->assertStringNotContainsString('canary', $stored);
        $this->assertStringNotContainsString('canary', (string) base64_decode(strtr(explode('.', $stored)[1], '-_', '+/'), true));
        $moved = PageCache::key('archive.after', '/archive/after/AAAAAAAAAAAAAAAAAAAA', 'en', CodePrefs::defaults(), 'classic', true, self::ORIGIN);
        Cache::put($moved, $stored, 5);
        $this->core('GET /archive', Http::response(['items' => [self::paste(['title' => 'other page'])], 'next' => null]));
        $this->get('/archive/after/AAAAAAAAAAAAAAAAAAAA')->assertOk()->assertDontSee('canary-title-71Q')->assertSee('other page');
    }

    public function test_theme_and_shortcut_cookies_keep_visitors_anonymous_and_are_part_of_the_key(): void
    {
        $this->withUnencryptedCookie('doxland_theme', 'green')->withUnencryptedCookie('doxland_keys', '0')->get('/archive')->assertOk()->assertCookieMissing('doxland_session');
        $this->withUnencryptedCookie('doxland_theme', 'green')->withUnencryptedCookie('doxland_keys', '0')->get('/archive')->assertOk();
        $this->assertCount(1, $this->coreRequests('GET /archive'));
        $this->assertIsString(Cache::get(PageCache::key('archive', '/archive', 'en', CodePrefs::defaults(), 'green', false, self::ORIGIN)));
        $this->unencryptedCookies = [];
        $this->withUnencryptedCookie('doxland_theme', 'amber')->get('/archive')->assertOk();
        $this->assertIsString(Cache::get(PageCache::key('archive', '/archive', 'en', CodePrefs::defaults(), 'classic', true, self::ORIGIN)));
        $this->assertNull(Cache::get(PageCache::key('archive', '/archive', 'en', CodePrefs::defaults(), 'amber', true, self::ORIGIN)));
    }

    public function test_a_sealed_key_service_bypasses_the_page_cache_without_serving_stored_pages(): void
    {
        $this->get('/archive')->assertOk();
        $this->keyd()->seal();
        $this->app->forgetScopedInstances();
        $this->get('/archive')->assertOk();
        $this->assertCount(2, $this->coreRequests('GET /archive'));
        $this->keyd()->unseal();
        $this->app->forgetScopedInstances();
        $this->get('/archive')->assertOk();
        $this->assertCount(2, $this->coreRequests('GET /archive'));
    }

    public function test_head_requests_are_answered_from_the_get_entry(): void
    {
        $this->get('/archive')->assertOk();
        $head = $this->call('HEAD', '/archive');
        $head->assertOk();
        $this->assertSame('', (string) $head->getContent());
        $this->assertCount(1, $this->coreRequests('GET /archive'));
    }

    public function test_pages_outside_the_list_and_error_pages_are_never_stored(): void
    {
        $this->core('GET /pastes/Ab3dE5gH9jK1/view', Http::response(['paste' => self::paste(), 'viewer' => self::viewer(), 'content' => self::highlighted([[['tx', 'x']]])]));
        $this->get('/p/Ab3dE5gH9jK1')->assertOk();
        $this->get('/p/Ab3dE5gH9jK1')->assertOk();
        $this->assertCount(2, $this->coreRequests('GET /pastes/Ab3dE5gH9jK1/view'));

        $this->core('GET /archive', self::coreError(429, 'rate_limited', ['retry_after' => 3]));
        $this->get('/archive/after/AAAAAAAAAAAAAAAAAAAA')->assertStatus(429);
        $this->get('/archive/after/AAAAAAAAAAAAAAAAAAAA')->assertStatus(429);
        $this->assertCount(2, $this->coreRequests('GET /archive'));
    }

    public function test_pages_that_mention_csrf_or_the_placeholder_are_refused(): void
    {
        foreach (['csrf tricks', 'x '.PageCache::PLACEHOLDER] as $title) {
            $this->core('GET /archive', Http::response(['items' => [self::paste(['title' => $title])], 'next' => null]));
            $this->get('/archive')->assertOk();
            $this->get('/archive')->assertOk();
        }
        $this->assertCount(4, $this->coreRequests('GET /archive'));
        $this->assertNull(PageCache::cacheable(new HtmlResponse('<input name="_token" value="x">', 200, ['Content-Type' => 'text/html']), str_repeat('A', 22).'=='));
        $this->assertNull(PageCache::cacheable(new HtmlResponse(str_repeat('x', PageCache::MAX_BODY_BYTES + 1), 200, ['Content-Type' => 'text/html']), str_repeat('A', 22).'=='));
        $this->assertNull(PageCache::cacheable(new HtmlResponse('ok', 200, ['Content-Type' => 'image/png']), str_repeat('A', 22).'=='));
    }

    public function test_pages_without_a_session_cookie_create_no_session(): void
    {
        foreach (['/tos', '/new', '/login', '/search'] as $path) {
            $this->assertSame([], $this->get($path)->headers->getCookies(), $path);
        }
    }

    public function test_a_concurrent_render_is_awaited_for_half_a_second_before_rendering_again(): void
    {
        $key = PageCache::key('archive', '/archive', 'en', CodePrefs::defaults(), 'classic', true, self::ORIGIN);
        $lock = Cache::lock($key.':lock', PageCache::LOCK_SECONDS);
        $this->assertTrue((bool) $lock->get());
        $this->get('/archive')->assertOk();
        $pauses = PageCache::pauses();
        $this->assertSame([5, 10, 20, 40, 50, 50, 50, 50, 50, 50, 50, 50, 25], $pauses);
        $this->assertSame(PageCache::WAIT_MS, array_sum($pauses));
        Sleep::assertSequence(array_map(static fn (int $pause): Sleep => Sleep::for($pause)->milliseconds(), $pauses));
        $this->assertCount(1, $this->coreRequests('GET /archive'));
        $this->assertNull(Cache::get($key));
        $lock->release();

        $this->get('/archive')->assertOk();
        $this->assertIsString(Cache::get($key));
    }

    public function test_a_waiting_request_takes_the_entry_written_meanwhile(): void
    {
        $key = PageCache::key('archive', '/archive', 'en', CodePrefs::defaults(), 'classic', true, self::ORIGIN);
        $lock = Cache::lock($key.':lock', PageCache::LOCK_SECONDS);
        $lock->get();
        Sleep::whenFakingSleep(function () use ($key): void {
            Cache::put($key, $this->sealedEntry($key, ['v' => 1, 'type' => 'text/html; charset=UTF-8', 'body' => '<p nonce="'.PageCache::PLACEHOLDER.'">cached</p>']), 5);
        });
        $response = $this->get('/archive')->assertOk()->assertSee('cached');
        $this->assertStringContainsString('nonce="'.self::nonce($response).'"', (string) $response->getContent());
        $this->assertSame([], $this->coreRequests('GET /archive'));
        $lock->release();
    }

    public function test_malformed_entries_are_ignored(): void
    {
        $key = PageCache::key('archive', '/archive', 'en', CodePrefs::defaults(), 'classic', true, self::ORIGIN);
        $other = PageCache::key('archive', '/archive/after/AAAAAAAAAAAAAAAAAAAA', 'en', CodePrefs::defaults(), 'classic', true, self::ORIGIN);
        $entries = [
            $this->sealedEntry($key, ['v' => 2, 'type' => 'text/html', 'body' => 'junk']),
            $this->sealedEntry($key, ['v' => 1, 'type' => 'image/png', 'body' => 'junk']),
            $this->sealedEntry($key, ['v' => 1, 'type' => 'text/html', 'body' => 7]),
            $this->sealedEntry($other, ['v' => 1, 'type' => 'text/html', 'body' => 'junk']),
            ['v' => 1, 'type' => 'text/html', 'body' => 'junk'],
            'junk',
        ];
        foreach ($entries as $entry) {
            Cache::put($key, $entry, 5);
            $this->get('/archive')->assertOk()->assertDontSee('junk');
            Cache::forget($key);
        }
        $this->assertCount(6, $this->coreRequests('GET /archive'));
    }

    public function test_a_listed_page_that_renders_a_form_is_refused_and_reported(): void
    {
        Route::middleware('web')->get('/_test/form', static fn (): HtmlResponse => new HtmlResponse('<form><input name="_token" value="x"></form>', 200, ['Content-Type' => 'text/html; charset=UTF-8']))->name('privacy');
        $this->app['router']->getRoutes()->refreshNameLookups();
        $warnings = [];
        Log::listen(static function (MessageLogged $event) use (&$warnings): void {
            if ($event->level === 'warning') {
                $warnings[] = [$event->message, array_intersect_key($event->context, ['kind' => true, 'route' => true])];
            }
        });
        $this->get('/_test/form')->assertOk();
        $this->get('/_test/form')->assertOk();
        $expected = ['page cache refused a page with a form', ['kind' => 'form_on_cacheable_page', 'route' => 'privacy']];
        $this->assertSame([$expected, $expected], $warnings);
        $this->assertNull(Cache::get(PageCache::key('privacy', '/_test/form', 'en', CodePrefs::defaults(), 'classic', true, self::ORIGIN)));
    }

    public function test_the_code_view_cookie_keeps_a_visitor_anonymous_and_is_part_of_the_key(): void
    {
        $this->withUnencryptedCookie('doxland_code', 'w1n0')->get('/archive')->assertOk()->assertCookieMissing('doxland_session');
        $this->withUnencryptedCookie('doxland_code', 'w1n0')->get('/archive')->assertOk();
        $this->assertCount(1, $this->coreRequests('GET /archive'));
        $this->assertIsString(Cache::get(PageCache::key('archive', '/archive', 'en', new CodePrefs(true, false), 'classic', true, self::ORIGIN)));
        $this->assertNull(Cache::get(PageCache::key('archive', '/archive', 'en', CodePrefs::defaults(), 'classic', true, self::ORIGIN)));

        $this->unencryptedCookies = [];
        $this->withUnencryptedCookie('doxland_code', 'forged-value')->get('/archive')->assertOk();
        $this->assertCount(2, $this->coreRequests('GET /archive'));
        $this->assertIsString(Cache::get(PageCache::key('archive', '/archive', 'en', CodePrefs::defaults(), 'classic', true, self::ORIGIN)));
        $this->unencryptedCookies = [];
        $this->get('/archive')->assertOk();
        $this->assertCount(2, $this->coreRequests('GET /archive'));

        $this->withUnencryptedCookie('doxland_code', 'w1n0')->withUnencryptedCookie('tracker', '1')->get('/archive')->assertOk();
        $this->assertCount(3, $this->coreRequests('GET /archive'));
    }

    public function test_cache_keys_bind_every_input(): void
    {
        $base = PageCache::key('archive.kind', '/archive/kind/text', 'en', CodePrefs::defaults(), 'classic', true, self::ORIGIN);
        $this->assertMatchesRegularExpression('/\Apage:v3:[0-9a-f]{64}\z/', $base);
        foreach ([
            PageCache::key('archive.kind', '/archive/kind/code', 'en', CodePrefs::defaults(), 'classic', true, self::ORIGIN),
            PageCache::key('archive', '/archive/kind/text', 'en', CodePrefs::defaults(), 'classic', true, self::ORIGIN),
            PageCache::key('archive.kind', '/archive/kind/text', 'tr', CodePrefs::defaults(), 'classic', true, self::ORIGIN),
            PageCache::key('archive.kind', '/archive/kind/text', 'en', new CodePrefs(true, true), 'classic', true, self::ORIGIN),
            PageCache::key('archive.kind', '/archive/kind/text', 'en', new CodePrefs(false, false), 'classic', true, self::ORIGIN),
            PageCache::key('archive.kind', '/archive/kind/text', 'en', CodePrefs::defaults(), 'classic', true, 'http://127.0.0.1:8080'),
            PageCache::key('archive.kind', '/archive/kind/text', 'en', CodePrefs::defaults(), 'green', true, self::ORIGIN),
            PageCache::key('archive.kind', '/archive/kind/text', 'en', CodePrefs::defaults(), 'classic', false, self::ORIGIN),
        ] as $other) {
            $this->assertNotSame($base, $other);
        }
    }

    public function test_kind_archive_pages_are_micro_cached_per_kind(): void
    {
        $this->core('GET /archive', Http::response(['items' => [self::paste(['kind' => 'text', 'lang' => 'en', 'dir' => 'ltr'])], 'next' => null]));
        $this->get('/archive/kind/text')->assertOk();
        $this->get('/archive/kind/text')->assertOk();
        $this->assertCount(1, $this->coreRequests('GET /archive'));
        $this->assertSame(5, PageCache::ROUTES['archive.kind']);
        $this->assertSame(5, PageCache::ROUTES['archive.kind.after']);
        $this->assertArrayNotHasKey('paste.as', PageCache::ROUTES);
        $this->assertArrayNotHasKey('search.kind', PageCache::ROUTES);
    }

    public function test_the_embed_ignores_the_code_view_cookie(): void
    {
        $this->core('GET /pastes/Ab3dE5gH9jK1/embed', Http::response(['paste' => self::paste(['size_bytes' => 2]), 'content' => self::highlighted([[['tx', 'x']]]), 'truncated' => false]));
        $this->withUnencryptedCookie('doxland_code', 'w1n0')->get('/p/Ab3dE5gH9jK1/embed')->assertOk();
        $this->unencryptedCookies = [];
        $this->get('/p/Ab3dE5gH9jK1/embed')->assertOk();
        $this->assertCount(1, $this->coreRequests('GET /pastes/Ab3dE5gH9jK1/embed'));
    }
}
