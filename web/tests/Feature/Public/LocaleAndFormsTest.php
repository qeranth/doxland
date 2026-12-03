<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Core\Data\Intel\Vocabulary;
use App\Models\User;
use App\Support\CsrfTokens;
use App\Support\MaskedTokens;
use Illuminate\Database\QueryException;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class LocaleAndFormsTest extends TestCase
{
    use FakesCore;
    use RefreshDatabase;

    protected function setUp(): void
    {
        parent::setUp();
        $this->core('GET /feed/home', Http::response(['pinned' => [], 'recent' => []]));
    }

    public function test_locale_resolution_order(): void
    {
        $this->get('/')->assertSee('<html lang="en" dir="ltr"', false)->assertSee(self::bracket($this->lang('common.nav.new')), false);
        $this->withHeader('Accept-Language', 'tr-TR,tr;q=0.9')->get('/')->assertSee('<html lang="tr" dir="ltr"', false)->assertSee(self::bracket($this->lang('common.nav.new', [], 'tr')), false)->assertSee($this->lang('common.tagline', [], 'tr'));
        $this->withHeader('Accept-Language', 'tr')->withUnencryptedCookie('doxland_locale', 'en')->get('/')->assertSee('<html lang="en" dir="ltr"', false);
        $this->flushHeaders();
        $this->withUnencryptedCookie('doxland_locale', 'xx')->get('/')->assertSee('<html lang="en" dir="ltr"', false);
        $this->withUnencryptedCookie('doxland_locale', 'tr')->get('/')->assertSee('<html lang="tr" dir="ltr"', false);

        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $user = self::user();
        $user->locale = 'tr';
        $this->actingAs($user)->withUnencryptedCookie('doxland_locale', 'en')->get('/')->assertSee('<html lang="en" dir="ltr"', false)->assertSee($this->lang('common.nav.logout'));
        $this->flushHeaders();
        $this->unencryptedCookies = [];
        $this->actingAs($user)->withHeader('Accept-Language', 'de')->get('/')->assertSee('<html lang="tr" dir="ltr"', false)->assertSee($this->lang('common.nav.logout', [], 'tr'))->assertSee($this->lang('common.nav.account_label', [], 'tr'));
    }

    public function test_every_registered_locale_renders_with_its_direction_and_headers(): void
    {
        $expected = ['ar' => 'rtl', 'fa' => 'rtl', 'ur' => 'rtl', 'pt-BR' => 'ltr', 'zh-CN' => 'ltr', 'fil' => 'ltr'];
        foreach ($expected as $code => $dir) {
            $response = $this->withUnencryptedCookie('doxland_locale', $code)->get('/');
            $response->assertOk()->assertSee('<html lang="'.$code.'" dir="'.$dir.'"', false);
            $response->assertHeader('Content-Language', $code);
            $vary = implode(',', $response->headers->all('vary'));
            $this->assertStringContainsString('Accept-Language', $vary);
            $this->assertStringContainsString('Cookie', $vary);
            $this->assertSame('no-store, private', $response->headers->get('Cache-Control'));
            $this->assertFalse($response->headers->has('ETag'));
        }
        $tags = [];
        foreach (array_keys($expected) as $code) {
            $this->unencryptedCookies = [];
            $tos = $this->withUnencryptedCookie('doxland_locale', $code)->get('/tos')->assertOk()->assertHeader('Content-Language', $code);
            $this->assertSame('no-cache, private', $tos->headers->get('Cache-Control'));
            $tags[$code] = (string) $tos->headers->get('ETag');
            $this->assertMatchesRegularExpression('#\AW/"[A-Za-z0-9_-]{32}"\z#', $tags[$code]);
        }
        $this->assertCount(count($expected), array_unique($tags));
        $this->unencryptedCookies = [];
        $this->withHeader('Accept-Language', 'zh-TW, ja;q=0.5')->get('/')->assertSee('<html lang="ja" dir="ltr"', false);
        $this->withHeader('Accept-Language', 'zh-Hant-HK')->get('/')->assertSee('<html lang="en" dir="ltr"', false);
    }

    /** @return array<mixed> */
    private function island(string $locale): array
    {
        $html = (string) $this->withUnencryptedCookie('doxland_locale', $locale)->get('/')->assertOk()->getContent();
        $this->assertSame(1, preg_match('#<script type="application/json" id="doxland-i18n" nonce="[A-Za-z0-9+/]{22}==">(.*?)</script>#s', $html, $match));
        $raw = $match[1] ?? '';
        $this->assertStringNotContainsString('<', $raw);
        $data = json_decode($raw, true, 8, JSON_THROW_ON_ERROR);
        $this->assertIsArray($data);

        return $data;
    }

    public function test_the_page_carries_a_json_island_with_the_client_messages(): void
    {
        $data = $this->island('tr');
        $this->assertSame('tr', $data['locale'] ?? null);
        $this->assertSame(['one', 'other'], $data['plurals'] ?? null);
        $messages = $data['messages'] ?? null;
        $this->assertIsArray($messages);
        $this->assertSame($this->lang('client.copyBlock', [], 'tr'), $messages['copyBlock'] ?? null);
        $this->assertSame(['one' => ':count satır', 'other' => ':count satır'], $messages['lines'] ?? null);

        $translator = app('translator');
        $this->assertIsString($translator->get('client.copyBlock', [], 'en'));
        $translator->addLines(['client.zzOnlyEnglish' => '[ english only ]', 'client.zzOnlyEnglishCount' => ':count item|:count items'], 'en');
        $data = $this->island('ru');
        $this->assertSame('ru', $data['locale'] ?? null);
        $this->assertSame(['one', 'few', 'many'], $data['plurals'] ?? null);
        $messages = $data['messages'] ?? null;
        $this->assertIsArray($messages);
        $this->assertSame($this->lang('client.copyBlock', [], 'ru'), $messages['copyBlock'] ?? null);
        $this->assertSame(['one' => ':count строка', 'few' => ':count строки', 'many' => ':count строк', 'other' => ':count строк'], $messages['lines'] ?? null);
        $this->assertSame('[ english only ]', $messages['zzOnlyEnglish'] ?? null);
        $this->assertSame(['one' => ':count item', 'other' => ':count items'], $messages['zzOnlyEnglishCount'] ?? null);
    }

    public function test_the_language_page_lists_every_locale_as_a_post_button(): void
    {
        $response = $this->get('/language')->assertOk();
        $response->assertSee(self::bracket('english'), false)->assertSee(self::bracket('العربية'), false)->assertSee(self::bracket('简体中文'), false)->assertSee(self::bracket('português (brasil)'), false);
        $response->assertSee('name="locale" value="pt-BR"', false)->assertSee('lang="ar" dir="rtl"', false);
        $this->assertSame(27, mb_substr_count((string) $response->getContent(), 'name="locale"'));
        $this->assertSame(27, mb_substr_count((string) $response->getContent(), '<input type="hidden" name="return_to" value="/language"><button type="submit" class="linkish" lang='));
        $this->get('/')->assertSee('<a href="http://127.0.0.1/language">'.self::bracket($this->lang('common.footer.change')).'</a>', false);
        $this->get('/language?x=1')->assertStatus(301);
    }

    public function test_language_switch_sets_a_hardened_cookie_and_returns_safely(): void
    {
        $response = $this->post('/language', ['locale' => 'tr', 'return_to' => '/p/Ab3dE5gH9jK1']);
        $response->assertStatus(303)->assertRedirect('/p/Ab3dE5gH9jK1');
        $cookie = $response->getCookie('doxland_locale', false);
        $this->assertNotNull($cookie);
        $this->assertSame('tr', $cookie->getValue());
        $this->assertTrue($cookie->isHttpOnly());
        $this->assertSame('lax', $cookie->getSameSite());
        $this->assertSame('/', $cookie->getPath());
        $this->assertNull($cookie->getDomain());

        $this->post('/language', ['locale' => 'tr', 'return_to' => '//evil.example'])->assertRedirect('/');
        $this->post('/language', ['locale' => 'tr', 'return_to' => 'https://evil.example'])->assertRedirect('/');
        $this->post('/language', ['locale' => 'xx', 'return_to' => '/archive'])->assertRedirect('/archive')->assertCookieMissing('doxland_locale');
        $this->post('/language', ['locale' => 'pt-br'])->assertCookieMissing('doxland_locale');
        $this->post('/language', ['locale' => ['tr']])->assertStatus(400);
        $this->assertSame('pt-BR', $this->post('/language', ['locale' => 'pt-BR'])->getCookie('doxland_locale', false)?->getValue());
    }

    public function test_secure_deployments_use_the_host_prefixed_cookie(): void
    {
        config(['session.secure' => true]);
        $cookie = $this->post('/language', ['locale' => 'en'])->getCookie('__Host-doxland_locale', false);
        $this->assertNotNull($cookie);
        $this->assertTrue($cookie->isSecure());
    }

    public function test_language_switch_updates_the_signed_in_users_preference(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $user = new User;
        $user->forceFill(['username' => 'carol_3', 'password' => 'tangerine-orbit-7731', 'role' => 'user', 'locale' => 'en'])->save();
        $this->actingAs($user)->post('/language', ['locale' => 'tr', 'return_to' => '/'])->assertStatus(303);
        $this->assertSame('tr', $user->refresh()->locale);
        $this->actingAs($user)->post('/language', ['locale' => 'zh-CN', 'return_to' => '/'])->assertStatus(303);
        $this->assertSame('zh-CN', $user->refresh()->locale);
    }

    public function test_the_database_accepts_exactly_the_registered_locales(): void
    {
        $user = new User;
        $user->forceFill(['username' => 'dana_04', 'password' => 'tangerine-orbit-7731', 'role' => 'user', 'locale' => 'pt-BR'])->save();
        $this->assertSame('pt-BR', $user->refresh()->locale);
        $this->expectException(QueryException::class);
        User::query()->whereKey($user->id)->update(['locale' => 'xx']);
    }

    public function test_language_switch_is_rate_limited(): void
    {
        for ($i = 0; $i < 30; $i++) {
            $this->post('/language', ['locale' => 'en'])->assertStatus(303);
        }
        $this->post('/language', ['locale' => 'en'])->assertStatus(429)->assertHeader('Retry-After');
    }

    public function test_csrf_token_is_always_required_outside_unit_test_mode(): void
    {
        $this->app->detectEnvironment(static fn (): string => 'qa');
        $this->post('/language', ['locale' => 'tr'])->assertStatus(419)->assertSee($this->lang('common.errors.419.title'));
        $this->withHeader('Sec-Fetch-Site', 'same-origin')->post('/search', ['q' => 'hello'])->assertStatus(419);

        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
        $session = ['_token' => 'csrf-token-value-0123456789abcdef0123'];
        $masked = MaskedTokens::mask($session['_token']);
        $this->withSession($session)->post('/search', ['q' => 'hello', '_token' => 'wrong'])->assertStatus(419);
        $this->withSession($session)->post('/search', ['q' => 'hello', '_token' => $session['_token']])->assertStatus(419);
        $this->withSession($session)->withHeader('Sec-Fetch-Site', 'cross-site')->post('/search', ['q' => 'hello', '_token' => $masked])->assertStatus(419);
        $this->flushHeaders();
        $this->withSession($session)->withHeader('Origin', 'https://evil.example')->post('/search', ['q' => 'hello', '_token' => $masked])->assertStatus(419);
        $this->flushHeaders();
        $this->withSession($session)->withHeader('Origin', 'null')->post('/search', ['q' => 'hello', '_token' => $masked])->assertStatus(419);
        $this->flushHeaders();
        $this->withSession($session)->withHeaders(['Origin' => 'null', 'Sec-Fetch-Site' => 'cross-site'])->post('/search', ['q' => 'hello', '_token' => $masked])->assertStatus(419);
        $this->flushHeaders();
        $this->withSession($session)->withHeaders(['Origin' => 'null', 'Sec-Fetch-Site' => 'same-origin'])->post('/search', ['q' => 'hello'])->assertStatus(419);
        $this->flushHeaders();
        $this->withSession($session)
            ->withHeaders(['Origin' => 'null', 'Sec-Fetch-Site' => 'same-origin'])
            ->post('/search', ['q' => 'hello', '_token' => $masked])
            ->assertStatus(303);
        $this->flushHeaders();
        $this->withSession($session)->withHeaders(['Origin' => 'http://127.0.0.1:9999', 'Sec-Fetch-Site' => 'same-origin'])->post('/search', ['q' => 'hello', '_token' => $masked])->assertStatus(419);

        $this->withSession($session)
            ->withHeaders(['Sec-Fetch-Site' => 'same-origin', 'Origin' => 'http://127.0.0.1'])
            ->post('/search', ['q' => 'hello', '_token' => MaskedTokens::mask($session['_token'])])
            ->assertStatus(303);
        $this->flushHeaders();
        $this->withSession($session)->post('/search', ['q' => 'hello', '_token' => $masked])->assertStatus(303);
        $this->withSession($session)->withHeader('X-CSRF-TOKEN', $masked)->post('/search', ['q' => 'hello'])->assertStatus(303);
    }

    public function test_guests_post_with_stateless_tokens_bound_to_the_form_and_the_day(): void
    {
        $this->app->detectEnvironment(static fn (): string => 'qa');
        $this->freezeTime();
        $csrf = $this->app->make(CsrfTokens::class);
        $search = MaskedTokens::mask($csrf->issue('search.submit'));
        $client = MaskedTokens::mask($csrf->issue(CsrfTokens::CLIENT));
        $same = ['Sec-Fetch-Site' => 'same-origin'];

        $this->withHeaders($same)->post('/search', ['q' => 'hello', '_token' => $search])->assertStatus(303)->assertRedirect('/search/hello');
        $this->withHeaders(['Origin' => 'http://127.0.0.1'])->post('/search', ['q' => 'hello', '_token' => $search])->assertStatus(303);
        $this->flushHeaders();
        $this->post('/search', ['q' => 'hello', '_token' => $search])->assertStatus(419);
        $this->withHeaders($same)->post('/language', ['locale' => 'tr', '_token' => $search])->assertStatus(419);
        $this->withHeaders($same)->post('/search', ['q' => 'hello', '_token' => $client])->assertStatus(419);
        $this->withHeaders($same + ['X-CSRF-TOKEN' => $client])->post('/search', ['q' => 'hello'])->assertStatus(303);
        $this->flushHeaders();
        $this->withHeaders($same + ['X-CSRF-TOKEN' => $search])->post('/search', ['q' => 'hello'])->assertStatus(419);
        $this->flushHeaders();
        $this->withHeaders($same)->post('/search', ['q' => 'hello', '_token' => MaskedTokens::unmask($search)])->assertStatus(419);
        $this->withHeaders(['Sec-Fetch-Site' => 'cross-site'])->post('/search', ['q' => 'hello', '_token' => $search])->assertStatus(419);
        $this->flushHeaders();

        $this->travel(CsrfTokens::TTL - 1)->seconds();
        $this->withHeaders($same)->post('/search', ['q' => 'hello', '_token' => $search])->assertStatus(303);
        $this->travel(2)->seconds();
        $this->withHeaders($same)->post('/search', ['q' => 'hello', '_token' => $search])->assertStatus(419);
    }

    public function test_guest_pages_bind_each_form_to_its_own_token_and_set_no_cookie(): void
    {
        $this->app->detectEnvironment(static fn (): string => 'qa');
        $first = $this->get('/search')->assertOk();
        $second = $this->get('/search')->assertOk();
        $this->assertSame([], $first->headers->getCookies());
        $html = (string) $first->getContent();
        $this->assertSame(1, preg_match('#<form[^>]*action="http://127\.0\.0\.1/search"[^>]*>.*?name="_token" value="([A-Za-z0-9_-]+)"#s', $html, $form));
        $this->assertSame(1, preg_match('#<meta name="csrf-token" content="([A-Za-z0-9_-]+)">#', $html, $meta));
        $this->assertSame(1, preg_match('#<form[^>]*action="http://127\.0\.0\.1/prefs/theme"[^>]*>.*?name="_token" value="([A-Za-z0-9_-]+)"#s', $html, $theme));
        $csrf = $this->app->make(CsrfTokens::class);
        $this->assertTrue($csrf->valid((string) MaskedTokens::unmask(($form[1] ?? '')), 'search.submit'));
        $this->assertFalse($csrf->valid((string) MaskedTokens::unmask(($form[1] ?? '')), CsrfTokens::CLIENT));
        $this->assertTrue($csrf->valid((string) MaskedTokens::unmask(($meta[1] ?? '')), CsrfTokens::CLIENT));
        $this->assertFalse($csrf->valid((string) MaskedTokens::unmask(($meta[1] ?? '')), 'search.submit'));
        $this->assertTrue($csrf->valid((string) MaskedTokens::unmask(($theme[1] ?? '')), 'prefs.theme'));
        $this->assertFalse($csrf->valid((string) MaskedTokens::unmask(($theme[1] ?? '')), 'search.submit'));
        $this->assertNotSame(($form[1] ?? ''), MaskedTokens::unmask(($form[1] ?? '')));
        $this->assertSame($first->headers->get('ETag'), $second->headers->get('ETag'));
        $this->assertNotSame($html, (string) $second->getContent());
        $this->withHeaders(['Sec-Fetch-Site' => 'same-origin'])->post('/search', ['q' => 'hello', '_token' => ($form[1] ?? '')])->assertStatus(303);
    }

    public function test_a_browser_without_a_session_signs_in_with_the_token_of_the_login_form(): void
    {
        $this->app->detectEnvironment(static fn (): string => 'qa');
        $page = $this->get('/login')->assertOk();
        $this->assertSame([], $page->headers->getCookies());
        $this->assertSame(1, preg_match('#<form[^>]*action="http://127\.0\.0\.1/login"[^>]*>.*?name="_token" value="([A-Za-z0-9_-]+)"#s', (string) $page->getContent(), $form));
        $token = $form[1] ?? '';
        $csrf = $this->app->make(CsrfTokens::class);
        $this->assertTrue($csrf->valid((string) MaskedTokens::unmask($token), 'login.store'));
        $body = ['_token' => $token, 'username' => 'nobody_here', 'password_proof' => ''];
        $same = ['Sec-Fetch-Site' => 'same-origin'];

        $this->withHeaders(['Sec-Fetch-Site' => 'cross-site'])->post('/login', $body)->assertStatus(419);
        $this->flushHeaders();
        $this->post('/login', $body)->assertStatus(419);
        $this->withHeaders($same)->post('/login', ['_token' => MaskedTokens::unmask($token)] + $body)->assertStatus(419);
        $this->withHeaders($same)->post('/login', ['_token' => MaskedTokens::mask($csrf->issue('search.submit'))] + $body)->assertStatus(419);
        $this->withHeaders($same + ['X-CSRF-TOKEN' => $token])->post('/login', ['username' => 'nobody_here'])->assertStatus(419);
        $this->flushHeaders();
        $this->withHeaders($same)->post('/login', $body)->assertStatus(303)->assertRedirect('/login');
    }

    public function test_error_pages_share_the_layout(): void
    {
        $this->get('/definitely/not/here')->assertNotFound()->assertSee($this->lang('common.errors.404.title'))->assertSee(self::bracket($this->lang('common.errors.home')), false)->assertSee('noindex', false);

        $this->core('GET /archive', Http::failedConnection());
        $this->get('/archive')->assertStatus(503)->assertSee($this->lang('common.errors.503.title'))->assertHeader('Retry-After', '30');

        $this->core('GET /archive', self::coreError(429, 'rate_limited', ['retry_after' => 42]));
        $this->get('/archive')->assertStatus(429)->assertHeader('Retry-After', '42')->assertSee($this->lang('common.errors.429.text', ['seconds' => 42]));

        $this->core('GET /archive', self::coreError(405, 'method_not_allowed'));
        $this->get('/archive')->assertStatus(500)->assertSee($this->lang('common.errors.500.title'));

        $this->core('GET /archive', self::coreError(403, 'banned'));
        $this->get('/archive')->assertStatus(403)->assertSee($this->lang('common.errors.codes.banned'));

        $this->withHeader('Accept-Language', 'tr')->get('/yok/boyle/bir/sayfa')->assertNotFound()->assertSee($this->lang('common.errors.404.title', [], 'tr'));
    }

    public function test_debug_output_is_never_rendered_in_production(): void
    {
        config(['app.debug' => false]);
        $this->core('GET /archive', Http::response(['items' => 'not a list', 'next' => null]));
        $response = $this->get('/archive');
        $response->assertStatus(503);
        $response->assertDontSee('not a list', false);
        $response->assertDontSee('CoreUnavailable', false);
        $response->assertDontSee('Stack trace', false);
        $response->assertDontSee('vendor/laravel', false);
    }

    public function test_the_document_languages_are_exactly_the_locale_registry(): void
    {
        $locales = config('doxland.locales');
        $this->assertIsArray($locales);
        $registry = array_keys($locales);
        $languages = Vocabulary::LANGS;
        sort($registry);
        sort($languages);
        $this->assertSame($registry, $languages);
    }
}
