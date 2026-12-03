<?php

declare(strict_types=1);

namespace Tests\Feature\Round8;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Http\Middleware\MaskTokens;
use App\Http\Middleware\NavProtocol;
use App\Http\Middleware\SecurityHeaders;
use App\Http\Middleware\TrackPageView;
use App\Support\Http\Secrets;
use App\Support\Nav\Envelope;
use App\Support\Nav\Nav;
use App\Support\PageId;
use DOMDocument;
use Illuminate\Http\Response;
use Illuminate\Session\TokenMismatchException;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Route;
use Illuminate\Testing\TestResponse;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\Support\ReadsViews;
use Tests\TestCase;

final class NavProtocolTest extends TestCase
{
    use FakesCore;
    use ReadsViews;

    private const ID = 'AbCdEf123456';

    private const GID = 'AbCdEfGhIjKlMnOpQrStUg';

    private const NAV = ['X-Doxland-Nav' => '1', 'X-Doxland-Nav-Purpose' => 'navigate', 'Accept' => Nav::TYPE, 'Sec-Fetch-Dest' => 'empty'];

    private const PREFETCH = ['X-Doxland-Nav' => '1', 'X-Doxland-Nav-Purpose' => 'prefetch', 'Accept' => Nav::TYPE, 'Sec-Fetch-Dest' => 'empty'];

    /**
     * @param  TestResponse<\Symfony\Component\HttpFoundation\Response>  $response
     * @return array<string, mixed>
     */
    private static function envelope(TestResponse $response): array
    {
        $response->assertOk()->assertHeader('Content-Type', Nav::CONTENT_TYPE)->assertHeader(Nav::HEADER, '1')->assertHeader('X-Content-Type-Options', 'nosniff');
        $envelope = Envelope::parse((string) $response->getContent());
        self::assertNotNull($envelope, 'not a strict version 1 envelope');
        self::assertSame(Nav::POLICY, $response->headers->get('Content-Security-Policy'));
        self::assertContains('X-Doxland-Nav', $response->getVary());
        self::assertContains('Accept-Encoding', $response->getVary());

        return $envelope;
    }

    /** @return list<string> */
    private static function islands(): array
    {
        $ids = [];
        $views = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator(resource_path('views'), \FilesystemIterator::SKIP_DOTS));
        foreach ($views as $file) {
            if ($file instanceof \SplFileInfo && str_ends_with($file->getFilename(), '.blade.php')
                && preg_match_all('/<script type="application\/json" id="([a-z0-9-]+)"/', (string) file_get_contents($file->getPathname()), $found) > 0) {
                $ids = [...$ids, ...$found[1]];
            }
        }

        return array_values(array_unique($ids));
    }

    private static function assertParserSafe(string $main, string $what): void
    {
        $document = new DOMDocument;
        $previous = libxml_use_internal_errors(true);
        $document->loadHTML('<!DOCTYPE html><html><head><meta charset="utf-8"></head><body>'.$main.'</body></html>', LIBXML_NONET);
        libxml_clear_errors();
        libxml_use_internal_errors($previous);
        $body = $document->getElementsByTagName('body')->item(0);
        self::assertNotNull($body, $what);
        foreach ($body->getElementsByTagName('*') as $element) {
            $name = mb_strtolower($element->nodeName);
            self::assertNotContains($name, ['base', 'meta', 'link', 'style', 'iframe', 'frame', 'object', 'embed'], $what);
            if ($name === 'script') {
                self::assertSame('application/json', $element->getAttribute('type'), $what);
                self::assertContains($element->getAttribute('id'), self::islands(), $what);
                self::assertSame(2, $element->attributes->length, $what);
            }
            foreach ($element->attributes as $attribute) {
                $attr = mb_strtolower($attribute->nodeName);
                self::assertFalse(str_starts_with($attr, 'on') || $attr === 'style' || $attr === 'nonce', $what.' '.$name.' '.$attr);
                if (in_array($attr, ['href', 'src', 'action', 'formaction', 'srcset', 'poster', 'xlink:href'], true)) {
                    self::assertDoesNotMatchRegularExpression('/\A\s*(?:javascript|data):/i', $attribute->nodeValue ?? '', $what);
                }
            }
            if ($name === 'form' && $element->hasAttribute('action')) {
                self::assertMatchesRegularExpression('#\A(?:http://127\.0\.0\.1)?/#', $element->getAttribute('action'), $what);
            }
        }
    }

    private function signedIn(?string $marker = null): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user());
        if ($marker !== null) {
            $this->withSession(['doxland.keyring_marker' => $marker]);
        }
    }

    public function test_a_guest_page_answers_a_strict_cacheable_envelope_beside_its_full_page(): void
    {
        $response = $this->get('/tos', self::NAV);
        $envelope = self::envelope($response);
        $this->assertSame(1, $envelope['v']);
        $this->assertSame(200, $envelope['status']);
        $this->assertSame('/tos', $envelope['url']);
        $this->assertSame('public', self::dig($envelope, 'page', 'class'));
        $this->assertSame('guest', self::dig($envelope, 'shell', 'session'));
        $this->assertSame('guest', self::dig($envelope, 'shell', 'role'));
        $this->assertSame(Nav::assets(), self::dig($envelope, 'shell', 'assets'));
        $this->assertTrue($response->headers->hasCacheControlDirective('public'));
        $this->assertSame('0', $response->headers->getCacheControlDirective('max-age'));
        $this->assertSame('5', $response->headers->getCacheControlDirective('s-maxage'));
        $this->assertSame([], $response->headers->getCookies());
        $etag = (string) $response->headers->get('ETag');
        $this->assertMatchesRegularExpression('#\AW/"f1-[A-Za-z0-9_-]{32}"\z#', $etag);
        $this->assertStringNotContainsString('<footer', self::text($envelope['main']));
        $this->assertStringNotContainsString('site-head', self::text($envelope['main']));
        $this->assertStringNotContainsString('csrf-token', self::text($envelope['main']));
        self::assertParserSafe(self::text($envelope['main']), '/tos');

        $again = $this->get('/tos', self::NAV + ['If-None-Match' => $etag])->assertStatus(304);
        $this->assertSame('', (string) $again->getContent());
        $this->assertContains('X-Doxland-Nav', $again->getVary());
        $this->assertSame($etag, $again->headers->get('ETag'));

        $page = $this->get('/tos')->assertOk()->assertHeader('Content-Type', 'text/html; charset=UTF-8');
        $this->assertContains('X-Doxland-Nav', $page->getVary());
        $this->assertNotSame($etag, $page->headers->get('ETag'));
        $this->assertStringStartsWith('<!DOCTYPE html>', (string) $page->getContent());
        $this->get('/tos', ['If-None-Match' => $etag])->assertOk();
    }

    public function test_only_the_exact_marker_from_a_fetch_gets_an_envelope(): void
    {
        foreach ([
            ['X-Doxland-Nav' => '2', 'Sec-Fetch-Dest' => 'empty'],
            ['X-Doxland-Nav' => 'true', 'Sec-Fetch-Dest' => 'empty'],
            ['X-Doxland-Nav' => '1', 'Sec-Fetch-Dest' => 'document'],
            ['X-Doxland-Nav' => '1'],
        ] as $headers) {
            $response = $this->get('/tos', $headers)->assertOk()->assertHeader('Content-Type', 'text/html; charset=UTF-8');
            $this->assertStringStartsWith('<!DOCTYPE html>', (string) $response->getContent());
        }
        config(['doxland.nav' => 'off']);
        $this->get('/tos', self::NAV)->assertOk()->assertHeader('Content-Type', 'text/html; charset=UTF-8');
    }

    public function test_statuses_inside_the_list_are_wrapped_with_the_real_status_and_path(): void
    {
        $missing = self::envelope($this->get('/no/such/page', self::NAV));
        $this->assertSame(404, $missing['status']);
        $this->assertSame('/no/such/page', $missing['url']);
        $this->assertSame('private', self::dig($missing, 'page', 'class'));

        $this->signedIn();
        $this->core('GET /dm/with/bob_02', self::coreError(400, 'bad'));
        $this->assertSame(400, self::dig(self::envelope($this->get('/messages/bob_02', self::NAV)), 'status'));
        $this->core('GET /dm/with/bob_02', self::coreError(405, 'odd'));
        $full = $this->get('/messages/bob_02', self::NAV)->assertStatus(500)->assertHeader('Content-Type', NavProtocol::UNWRAPPED_TYPE);
        $this->assertSame('', (string) $full->getContent());
        $this->assertContains('X-Doxland-Nav', $full->getVary());
    }

    public function test_classes_decide_caching_and_secrets_are_never_compressed(): void
    {
        $marker = str_repeat('B', 43);
        $this->signedIn($marker);
        $this->core('GET /dm/conversations', Http::response(['items' => [], 'next' => null]));
        $this->core('GET /dm/unread', Http::response(['conversations' => 0, 'requests' => 0]));
        $response = $this->get('/messages', self::NAV);
        $envelope = self::envelope($response);
        $this->assertSame('protected', self::dig($envelope, 'page', 'class'));
        $this->assertSame('no-store, private', $response->headers->get('Cache-Control'));
        $this->assertFalse($response->headers->has('ETag'));
        $this->assertSame(Nav::digest($marker), self::dig($envelope, 'shell', 'session'));
        $this->assertSame('user', self::dig($envelope, 'shell', 'role'));
        $this->assertFalse($response->headers->has(Secrets::HEADER));

        $secret = $this->get('/account/api-keys', self::NAV);
        $this->assertSame('secret', self::dig(self::envelope($secret), 'page', 'class'));
        $this->assertSame('no', $secret->headers->get(Secrets::HEADER));
        $this->assertSame('no-store, private', $secret->headers->get('Cache-Control'));

        $private = $this->get('/keyboard', self::NAV);
        $this->assertSame('private', self::dig(self::envelope($private), 'page', 'class'));
        $this->assertSame('no-store, private', $private->headers->get('Cache-Control'));
    }

    public function test_prefetches_outside_the_list_are_refused_before_any_work(): void
    {
        $this->core('GET /pastes/'.self::ID.'/view', Http::response(['paste' => self::paste(), 'viewer' => self::viewer(), 'content' => self::highlighted([[['tx', 'x']]])]));
        foreach (['/p/'.self::ID, '/random', '/login', '/p/'.self::ID.'/delete'] as $path) {
            $response = $this->get($path, self::PREFETCH)->assertNoContent()->assertHeader(Nav::REFUSED, 'refused');
            $this->assertSame('no-store, private', $response->headers->get('Cache-Control'));
            $this->assertContains('X-Doxland-Nav', $response->getVary());
        }
        $this->assertSame([], $this->coreRequests('GET /pastes/'.self::ID.'/view'));
        $this->post('/search', ['q' => 'x'], self::PREFETCH)->assertNoContent();
    }

    public function test_every_shell_page_outside_the_list_refuses_a_prefetch_before_any_work(): void
    {
        $samples = ['id' => 'AbCdEf123456', 'uuid' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4b6c', 'username' => 'bob_02', 'tag' => 'ink', 'cursor' => 'AbCdEfGhIjKlMnOpQr',
            'gid' => self::GID, 'n' => '2', 'a' => '1', 'b' => '2', 'view' => 'code', 'kind' => 'code', 'week' => '2026-w45', 'date' => '2026-11-01', 'position' => '0',
            'variant' => 'thumb', 'att' => str_repeat('a', 32), 'product' => 'rich', 'ref' => 'abcdefghjkmnpqrs', 'dashed' => 'abcd-efgh-jkmn-pqrs', 'seq' => '1',
            'query' => 'hello', 'prefix' => 'in', 'status' => 'held', 'target' => 'paste', 'state' => 'dead', 'rank' => 'rich', 'token' => str_repeat('A', 43), 'path' => 'browse'];
        $refused = 0;
        $allowed = 0;
        foreach (Route::getRoutes()->getRoutes() as $route) {
            $name = $route->getName();
            if (! is_string($name) || ! in_array('GET', $route->methods(), true) || str_starts_with($name, 'admin.') || str_starts_with($name, 'j.')
                || str_starts_with($name, 'internal.') || str_starts_with($name, 'api.') || in_array($name, TrackPageView::NOT_PAGES, true) || in_array('web', $route->excludedMiddleware(), true)) {
                continue;
            }
            $parameters = [];
            foreach ($route->parameterNames() as $parameter) {
                self::assertIsString($parameter);
                $parameters[$parameter] = $samples[$parameter] ?? 'x';
            }
            $uri = route($name, $parameters, false);
            $request = request()->create($uri);
            if (! Route::getRoutes()->match($request)->named($name)) {
                continue;
            }
            $probe = $this->get($uri, self::PREFETCH);
            if ($probe->getStatusCode() === 204 && $probe->headers->get(Nav::REFUSED) === 'refused') {
                $refused++;
                $this->assertTrue(! NavProtocol::prefetchable($request->setRouteResolver(static fn () => $route)) || in_array($name, ['home', 'paste.new'], true), $name);
            } else {
                $allowed++;
                $this->assertTrue(NavProtocol::prefetchable($request->setRouteResolver(static fn () => $route)), $name);
            }
        }
        $this->assertGreaterThan(80, $refused);
        $this->assertGreaterThan(30, $allowed);
        $this->assertSame([], $this->coreRequests('GET /pastes/AbCdEf123456/view'));
        $this->assertSame([], $this->coreRequests('POST /pow/challenge'));
    }

    public function test_a_prefetch_carries_the_prefetch_page_id_and_core_refusals_become_the_refusal(): void
    {
        $this->core('GET /discover/recent', Http::response(['items' => [], 'next' => null]));
        self::envelope($this->get('/browse', self::PREFETCH));
        $sent = $this->coreRequests('GET /discover/recent');
        $this->assertNotSame([], $sent);
        $page = self::header($sent[0], PageId::HEADER);
        $this->assertMatchesRegularExpression('/\A[A-Za-z0-9_-]{22}\.p\z/', $page);

        Cache::flush();
        $this->get('/browse', self::NAV)->assertOk();
        $navigate = $this->coreRequests('GET /discover/recent');
        $this->assertMatchesRegularExpression('/\A[A-Za-z0-9_-]{22}\z/', self::header($navigate[count($navigate) - 1], PageId::HEADER));

        $this->core('GET /discover/recent', self::coreError(409, 'prefetch_refused'));
        $this->get('/browse/after/AbCdEfGhIjKlMnOpQr', self::PREFETCH)->assertNoContent()->assertHeader(Nav::REFUSED, 'refused');
        $this->get('/browse/after/AbCdEfGhIjKlMnOpQr', self::NAV)->assertOk();
    }

    public function test_a_prefetched_answer_that_turns_out_protected_or_secret_is_dropped(): void
    {
        Route::middleware('web')->get('/docs/probe/{level}', static function (string $level): Response {
            Nav::classify(request(), $level === 'secret' ? 'secret' : 'protected');

            return response()->view('pages.tos');
        })->name('docs.probe');
        foreach (['protected', 'secret'] as $kind) {
            $this->get('/docs/probe/'.$kind, self::PREFETCH)->assertNoContent()->assertHeader(Nav::REFUSED, 'refused');
            $this->assertSame($kind, self::dig(self::envelope($this->get('/docs/probe/'.$kind, self::NAV)), 'page', 'class'));
        }
    }

    public function test_home_and_new_are_refused_for_prefetch_while_they_need_proof_of_work(): void
    {
        $this->get('/new', self::PREFETCH)->assertNoContent()->assertHeader(Nav::REFUSED, 'refused');
        $this->get('/', self::PREFETCH)->assertNoContent();
        $this->assertSame([], $this->coreRequests('POST /pow/challenge'));
        $new = self::envelope($this->get('/new', self::NAV));
        $this->assertSame('/new', $new['url']);
        $this->assertSame(1, preg_match('/name="_token" value="([A-Za-z0-9_-]+)"/', self::text($new['main'])));
        $this->assertStringNotContainsString(MaskTokens::MARKER, self::text($new['main']));
    }

    public function test_forms_post_in_place_redirect_rerender_and_recover_from_419(): void
    {
        $this->post('/search', ['q' => 'hello world'], self::NAV)->assertStatus(303)->assertHeader('Location');
        $rerender = self::envelope($this->post('/new', ['content' => 'x'], self::NAV));
        $this->assertSame(422, $rerender['status']);
        $this->assertSame('/new', $rerender['url']);
        Route::middleware('web')->post('/docs/expired', static function (): never {
            throw new TokenMismatchException('expired');
        })->name('docs.expired');
        $expired = self::envelope($this->post('/docs/expired', [], self::NAV));
        $this->assertSame(419, $expired['status']);

        $this->signedIn();
        $this->core('POST /friends/bob_02/request', Http::response(['state' => 'sent']));
        $this->post('/friends/bob_02/request', ['back' => 'user.show'], self::NAV)->assertStatus(303)->assertRedirect('/u/bob_02');
        $this->post('/logout', [], self::NAV)->assertHeader('Content-Type', 'text/html; charset=UTF-8');
        $language = $this->post('/language', ['locale' => 'tr'], self::NAV);
        $this->assertNotSame(Nav::CONTENT_TYPE, $language->headers->get('Content-Type'));
    }

    public function test_the_admin_panel_and_machine_routes_never_answer_an_envelope(): void
    {
        $this->signedIn();
        $this->get('/admin', self::NAV)->assertHeader('Content-Type', 'text/html; charset=UTF-8');
        $this->get('/inbox/count', self::NAV + ['Accept' => 'application/json'])->assertHeader('Content-Type', 'application/json');
        $this->get('/account/keyring/wrap', self::NAV)->assertForbidden();
    }

    public function test_every_page_renders_a_fragment_the_client_parser_accepts_in_its_class(): void
    {
        foreach (['/tos', '/privacy', '/rules', '/contact', '/keyboard', '/verify', '/docs/api', '/docs/cli', '/language', '/search', '/login', '/register', '/no/such/page'] as $path) {
            self::assertFragment(self::envelope($this->get($path, self::NAV)), $path);
        }
        $this->core('GET /pastes/'.self::ID.'/view', Http::response(['paste' => self::paste(['id' => self::ID, 'encrypted' => true, 'syntax' => 'text', 'title' => '']),
            'viewer' => self::viewer(), 'content' => ['mode' => 'encrypted', 'envelope' => 'RFhFMg']]));
        $this->core('GET /pastes/'.self::ID.'/comments', Http::response(['items' => [], 'next' => null]));
        $encrypted = self::envelope($this->get('/p/'.self::ID, self::NAV));
        self::assertFragment($encrypted, '/p/'.self::ID);
        $this->assertSame('protected', self::dig($encrypted, 'page', 'class'));

        $this->signedIn(str_repeat('C', 42).'A');
        $this->core('GET /friends', Http::response(['items' => [], 'next' => null]));
        $this->core('GET /friends/requests', Http::response(['items' => [], 'next' => null]));
        $this->core('GET /friends/settings', Http::response(['requests' => 'everyone', 'list' => 'me', 'group_adds' => true]));
        $this->core('GET /groups', Http::response(['items' => [], 'next' => null]));
        $this->core('GET /groups/'.self::GID, Http::response(self::group()));
        $this->core('GET /groups/'.self::GID.'/members', Http::response(['items' => [], 'next' => null]));
        $this->core('GET /dm/conversations', Http::response(['items' => [], 'next' => null]));
        $this->core('GET /dm/unread', Http::response(['conversations' => 0, 'requests' => 0]));
        $this->core('GET /dm/with/bob_02', Http::response(['with' => ['username' => 'bob_02', 'rank' => null, 'role' => 'user', 'style' => null, 'crew' => null],
            'user_id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4b6c', 'conv' => null, 'can_send' => true, 'state' => 'waiting', 'first' => 'request']));
        foreach (['/keyboard' => 'private', '/friends' => 'private', '/friends/requests' => 'private', '/friends/sent' => 'private', '/groups' => 'protected',
            '/groups/new' => 'protected', '/groups/'.self::GID => 'protected', '/groups/'.self::GID.'/members' => 'protected', '/groups/'.self::GID.'/report' => 'protected',
            '/messages' => 'protected', '/messages/new' => 'protected', '/messages/bob_02' => 'protected', '/messages/nobody_9' => 'protected'] as $path => $class) {
            $envelope = self::envelope($this->get($path, self::NAV));
            self::assertFragment($envelope, $path);
            $this->assertSame($class, self::dig($envelope, 'page', 'class'), $path);
        }
    }

    /** @param array<string, mixed> $envelope */
    private static function assertFragment(array $envelope, string $what): void
    {
        $main = self::text($envelope['main']);
        self::assertParserSafe($main, $what);
        $protectedContent = preg_match('/id="doxland-(?:e2e-[a-z-]+|keyring|crew-key|vault|vaults|dm-evidence|review-token|review-photo)"|data-group\b|data-messages\b|data-e2e\b/', $main) === 1;
        if ($protectedContent) {
            self::assertContains(self::dig($envelope, 'page', 'class'), ['protected', 'secret'], $what.' carries protected material');
        }
    }

    /** @return array<string, mixed> */
    private static function group(): array
    {
        return ['gid' => self::GID, 'family' => 'group', 'crew_tag' => null, 'role' => 'admin', 'state' => 'member', 'members' => 3, 'epoch' => 2, 'state_version' => 1,
            'unread' => false, 'muted' => false, 'rotation_due' => false, 'activity_minute' => '2026-11-08T10:00:00Z', 'log_head' => 4, 'next_seq' => 10, 'devices_version' => 3];
    }

    public function test_the_shell_policy_is_on_every_shell_page_and_the_admin_panel_keeps_its_own(): void
    {
        $page = $this->get('/rules')->assertOk();
        preg_match("/'nonce-([^']+)'/", (string) $page->headers->get('Content-Security-Policy'), $nonce);
        $this->assertSame(SecurityHeaders::shellPolicy($nonce[1] ?? '', false), $page->headers->get('Content-Security-Policy'));
        foreach (['admin.dashboard' => false, 'admin.reports.show' => false, 'rules' => true, 'paste.show' => true] as $name => $shell) {
            $request = request()->create('/');
            $route = Route::getRoutes()->getByName($name);
            $this->assertNotNull($route);
            $request->setRouteResolver(static fn () => $route);
            $this->assertSame($shell, SecurityHeaders::inShell($request), $name);
        }
    }
}
