<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use App\Core\Data\Grant;
use App\Core\Data\Intel\Document;
use App\Core\Data\Intel\Kind;
use App\Core\Data\ViewContent;
use App\Support\CodePrefs;
use App\Support\ViewGrants;
use Closure;
use Illuminate\Contracts\Redis\Factory as RedisFactory;
use Illuminate\Log\Events\MessageLogged;
use Illuminate\Redis\Connections\Connection;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\Facades\Log;
use Illuminate\Support\Facades\Route;
use Illuminate\Testing\TestResponse;
use Symfony\Component\HttpFoundation\Cookie;
use Symfony\Component\HttpFoundation\Response;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\Support\ReadsViews;
use Tests\TestCase;

final class PasteViewTest extends TestCase
{
    use FakesCore;
    use ReadsViews;

    private const ID = 'Ab3dE5gH9jK1';

    /**
     * @param  array<string, mixed>  $paste
     * @param  array<string, mixed>  $content
     * @param  array<string, bool>  $viewer
     */
    private function fakeView(array $paste, array $content, array $viewer = []): void
    {
        $this->core('GET /pastes/'.self::ID.'/view', Http::response([
            'paste' => self::paste($paste),
            'viewer' => self::viewer($viewer),
            'content' => $content,
        ]));
        $this->core('GET /pastes/'.self::ID.'/comments', Http::response(['items' => [], 'next' => null]));
    }

    public function test_highlighted_paste_renders_meta_actions_and_gutter(): void
    {
        $this->fakeView(['comment_count' => 0, 'line_count' => 2, 'size_bytes' => 21, 'views' => 41], self::highlighted([
            [['kw', 'def'], ['tx', ' '], ['fn', 'f'], ['pu', '():']],
            [['tx', '    '], ['kw', 'return'], ['tx', ' '], ['nu', '1']],
        ]), ['can_fork' => true]);
        $response = $this->get('/p/'.self::ID);
        $response->assertOk();
        $html = (string) $response->getContent();
        $this->assertStringContainsString('<bdi>hello world</bdi>', $html);
        foreach (['<bdi>alice_01</bdi></a>', '<time datetime="2026-10-31T09:00:00Z"', '<bdi>Python</bdi>', '<bdi>2 lines</bdi>', "<dt>views</dt>\n<dd>41</dd>"] as $piece) {
            $this->assertStringContainsString($piece, $html);
        }
        $this->assertStringContainsString('<tr id="L1"><td class="ln"><a href="#L1">1</a></td><td class="lc"><span class="t-kw">def</span> <span class="t-fn">f</span><span class="t-pu">():</span></td></tr>', $html);
        $this->assertStringContainsString('href="http://127.0.0.1/raw/'.self::ID.'"', $html);
        $this->assertStringContainsString('href="http://127.0.0.1/p/'.self::ID.'/download"', $html);
        $this->assertStringContainsString('action="http://127.0.0.1/p/'.self::ID.'/fork"', $html);
        $this->assertStringNotContainsString('/clone', $html);
        $this->assertStringContainsString('trusted-types doxland doxland-nav', (string) $response->headers->get('Content-Security-Policy'));
        $this->assertStringContainsString('href="http://127.0.0.1/p/'.self::ID.'/report"', $html);
        $this->assertStringNotContainsString('/p/'.self::ID.'/delete', $html);
        $this->assertMatchesRegularExpression('/data-copy="#paste-text" data-copy-toast="text"\s*>/', $html);
        $this->assertStringContainsString("<textarea id=\"paste-text\" class=\"copy-source\" hidden readonly tabindex=\"-1\" aria-hidden=\"true\">\ndef f():\n    return 1</textarea>", $html);
        $this->assertStringNotContainsString('noindex', $html);
        $response->assertHeader('Cache-Control', 'no-cache, private');
        $this->assertMatchesRegularExpression('#\AW/"[A-Za-z0-9_-]{32}"\z#', (string) $response->headers->get('ETag'));
        $this->assertSame([], $response->headers->getCookies());
    }

    public function test_private_pastes_are_noindex_and_reads_carry_no_unlock_token(): void
    {
        $envelope = '{"v":1,"kdf":"none","salt":"wMHCw8TFxsfIycrLzM3Ozw","iv":"4OHi4-Tl5ufo6err","ct":"AAAA"}';
        $this->fakeView(['visibility' => 'unlisted', 'encrypted' => true, 'syntax' => 'text'], ['mode' => 'encrypted', 'envelope' => $envelope], ['can_delete' => true, 'is_owner' => true]);
        $html = (string) $this->withSession(['unlock' => [[self::ID, 'ut1.'.(time() + 600).'.'.str_repeat('A', 43)]]])->get('/p/'.self::ID)->getContent();
        $this->assertStringContainsString('<meta name="robots" content="noindex, nofollow">', $html);
        $this->assertStringNotContainsString('/raw/'.self::ID, $html);
        [$request] = $this->coreRequests('GET /pastes/'.self::ID.'/view');
        $this->assertSame(self::CORE.'/internal/v1/pastes/'.self::ID.'/view', $request->url());
    }

    public function test_the_legacy_unlock_route_is_gone(): void
    {
        $this->post('/p/'.self::ID.'/unlock', ['password' => 'hunter22'])->assertNotFound();
        $this->assertSame([], $this->coreRequests('POST /pastes/'.self::ID.'/unlock'));
        $this->assertFalse(Route::has('paste.unlock'));
    }

    public function test_burn_after_read_interstitial_never_burns_on_get(): void
    {
        $this->core('GET /pastes/'.self::ID.'/view', self::coreError(409, 'burn_confirmation_required', ['paste' => self::paste(['burn_after_read' => true, 'comments_enabled' => false])]));
        $response = $this->get('/p/'.self::ID);
        $response->assertOk();
        $response->assertViewIs('paste.burn')->assertSee($this->lang('public.burn.text'));
        $response->assertSee('action="http://127.0.0.1/p/'.self::ID.'/read"', false);
        $this->assertSame([], $this->coreRequests('POST /pastes/'.self::ID.'/consume'));
    }

    public function test_burn_confirmation_consumes_then_rereads_with_the_grant(): void
    {
        $exp = time() + 60;
        $grant = 'vg1.'.$exp.'.1.'.str_repeat('G', 43);
        $burned = self::paste(['burn_after_read' => true, 'comments_enabled' => false, 'consumed' => true]);
        $this->core('POST /pastes/'.self::ID.'/consume', Http::response([
            'paste' => $burned,
            'viewer' => self::viewer(),
            'content' => self::highlighted([[['tx', 'the secret']]]),
            'grant' => ['token' => $grant, 'expires_at' => gmdate('Y-m-d\TH:i:s\Z', $exp), 'views_left' => null],
        ]));
        $confirmed = $this->post('/p/'.self::ID.'/read')->assertStatus(303)->assertRedirect('/p/'.self::ID);
        $cookie = self::grantCookie($confirmed);
        $this->assertSame('/p/'.self::ID, $cookie->getPath());
        $this->assertTrue($cookie->isHttpOnly());
        $this->assertSame('strict', $cookie->getSameSite());
        $this->assertSame($exp, $cookie->getExpiresTime());
        $this->assertNull(session('grants'));
        [$request] = $this->coreRequests('POST /pastes/'.self::ID.'/consume');
        $this->assertSame(['unlock_token' => null, 'grant' => null, 'as' => null], $this->coreBody($request));

        $this->fakeView(['burn_after_read' => true, 'comments_enabled' => false, 'consumed' => true], self::highlighted([[['tx', 'the secret']]]));
        $response = $this->withCookie(ViewGrants::COOKIE, $grant)->get('/p/'.self::ID);
        $response->assertOk()->assertSee('the secret');
        $this->assertStringContainsString('no-cache', (string) $response->headers->get('Cache-Control'));
        $response->assertViewHas('burned', true);
        $this->assertSame($grant, $this->viewObject($response, 'grant', Grant::class)->token);
        [$view] = $this->coreRequests('GET /pastes/'.self::ID.'/view');
        $this->assertSame(self::CORE.'/internal/v1/pastes/'.self::ID.'/view?grant='.rawurlencode($grant), $view->url());
        $this->assertSame([], $this->coreRequests('GET /pastes/'.self::ID.'/comments'));

        $this->post('/p/'.self::ID.'/read');
        $requests = $this->coreRequests('POST /pastes/'.self::ID.'/consume');
        $this->assertSame($grant, $this->coreBody($requests[1])['grant']);

        $this->core('POST /pastes/'.self::ID.'/consume', self::coreError(410, 'gone', ['reason' => 'burned']));
        $this->post('/p/'.self::ID.'/read')->assertStatus(410)->assertSee($this->lang('common.errors.gone.burned'));
    }

    public function test_forged_or_expired_grants_never_reach_core(): void
    {
        $this->fakeView([], self::highlighted([[['tx', 'x']]]));
        foreach (['vg1.'.(time() - 5).'.1.'.str_repeat('G', 43), 'vg1.'.(time() + 600).'.1.'.str_repeat('G', 43), 'vg1.'.(time() + 30).'.1001.'.str_repeat('G', 43), 'javascript:alert(1)'] as $grant) {
            $this->withCookie(ViewGrants::COOKIE, $grant)->get('/p/'.self::ID)->assertOk();
        }
        foreach ($this->coreRequests('GET /pastes/'.self::ID.'/view') as $request) {
            $this->assertSame(self::CORE.'/internal/v1/pastes/'.self::ID.'/view', $request->url());
        }
    }

    public function test_a_malformed_grant_from_core_fails_closed(): void
    {
        $this->core('POST /pastes/'.self::ID.'/consume', Http::response([
            'paste' => self::paste(['burn_after_read' => true, 'comments_enabled' => false]),
            'viewer' => self::viewer(),
            'content' => self::highlighted([[['tx', 'x']]]),
            'grant' => ['token' => 'vg1.'.(time() + 60).'.1.'.str_repeat('G', 43), 'expires_at' => '2020-01-01T00:00:00Z', 'views_left' => null],
        ]));
        $response = $this->post('/p/'.self::ID.'/read')->assertStatus(503);
        $this->assertSame([], array_filter($response->headers->getCookies(), static fn (Cookie $cookie): bool => $cookie->getName() === ViewGrants::COOKIE));
    }

    public function test_view_limited_pastes_show_the_interstitial_with_the_count(): void
    {
        $this->core('GET /pastes/'.self::ID.'/view', self::coreError(409, 'view_confirmation_required', ['paste' => self::paste(['max_views' => 5, 'views_left' => 3, 'comments_enabled' => false])]));
        $response = $this->get('/p/'.self::ID);
        $response->assertOk()->assertViewIs('paste.burn')->assertViewHas('limited', true)->assertViewHas('viewsLeft', 3);
        $response->assertSee('action="http://127.0.0.1/p/'.self::ID.'/read"', false);
        $this->assertSame([], $this->coreRequests('POST /pastes/'.self::ID.'/consume'));
    }

    public function test_missing_and_gone_pastes(): void
    {
        $this->get('/p/Nope00000000')->assertNotFound()->assertSee($this->lang('common.errors.404.title'));
        foreach (['expired', 'burned', 'owner', 'token', 'removed', 'purged', 'view_limit', 'legacy_expired'] as $reason) {
            $this->core('GET /pastes/'.self::ID.'/view', self::coreError(410, 'gone', ['reason' => $reason]));
            $this->get('/p/'.self::ID)->assertStatus(410)->assertSee($this->lang('common.errors.gone.'.$reason));
        }
    }

    public function test_hidden_and_removed_notices(): void
    {
        $this->fakeView(['status' => 'hidden'], self::highlighted([[['tx', 'x']]]), ['is_owner' => true]);
        $this->get('/p/'.self::ID)->assertOk()->assertSee($this->lang('public.show.hidden'));
        $this->fakeView(['status' => 'removed'], self::highlighted([[['tx', 'x']]]), ['is_staff' => true]);
        $this->get('/p/'.self::ID)->assertOk()->assertSee($this->lang('public.show.removed_owner'))->assertDontSee('/raw/'.self::ID, false);
    }

    public function test_encrypted_paste_embeds_the_envelope_safely(): void
    {
        $envelope = '{"v":1,"kdf":"none","salt":"wMHCw8TFxsfIycrLzM3Ozw","iv":"4OHi4-Tl5ufo6err","ct":"</script><script>alert(1)</script>"}';
        $this->fakeView(['encrypted' => true, 'syntax' => 'text'], ['mode' => 'encrypted', 'envelope' => $envelope]);
        $html = (string) $this->get('/p/'.self::ID)->assertOk()->getContent();
        $this->assertSame(1, preg_match('#<script type="application/json" id="doxland-e2e-envelope"[^>]*>(.*?)</script>#s', $html, $match));
        $this->assertSame($envelope, json_decode($match[1] ?? '', false, 4, JSON_THROW_ON_ERROR));
        $this->assertStringNotContainsString('<script>alert(1)', $html);
        $this->assertStringContainsString('data-e2e-view', $html);
        $this->assertStringNotContainsString('/download', $html);
        $this->assertStringNotContainsString('/clone', $html);
        $this->assertStringNotContainsString('id="paste-text"', $html);
        $this->assertStringContainsString('noindex', $html);
    }

    public function test_oversized_view_falls_back_to_capped_plain_text(): void
    {
        $lines = [];
        for ($i = 0; $i < 20000; $i++) {
            $lines[] = [['tx', str_repeat('x', 400)]];
        }
        $this->core('GET /pastes/'.self::ID.'/view', Http::response(['paste' => self::paste(), 'viewer' => self::viewer(), 'content' => self::highlighted($lines)]));
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste(['line_count' => 12001]), 'content' => str_repeat("<b>line</b>\r\n", 12001)]));
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(['line_count' => 12001]), 'viewer' => self::viewer()]));
        $this->core('GET /pastes/'.self::ID.'/comments', Http::response(['items' => [], 'next' => null]));
        $response = $this->get('/p/'.self::ID)->assertOk();
        $html = (string) $response->getContent();
        $fallback = $this->viewObject($response, 'fallback', ViewContent::class);
        $this->assertTrue($fallback->truncated);
        $this->assertSame('plain', $fallback->mode);
        $this->assertCount(10000, $fallback->lines);
        $this->assertSame([['tx', '<b>line</b>']], $fallback->lines[0]);
        $response->assertViewHas('document', null);
        $response->assertViewHas('copyText', null);
        $this->assertStringContainsString('&lt;b&gt;line&lt;/b&gt;', $html);
        $this->assertStringNotContainsString('<b>line</b>', $html);
        $this->assertStringNotContainsString('id="paste-text"', $html);
    }

    public function test_comments_render_escaped_with_links_and_pager(): void
    {
        $this->core('GET /pastes/'.self::ID.'/view', Http::response([
            'paste' => self::paste(['comment_count' => 2]),
            'viewer' => self::viewer(),
            'content' => self::highlighted([[['tx', 'x']]]),
        ]));
        $this->core('GET /pastes/'.self::ID.'/comments', Http::response(['items' => [[
            'id' => '0199a2b4-0000-7000-8000-000000000001', 'paste_id' => self::ID, 'author_id' => '0199a2b4-0000-7000-8000-000000000009',
            'author_name' => 'bob', 'body' => "<img src=x onerror=alert(1)>\n\u{202E}reversed https://evil.example", 'status' => 'visible', 'created_at' => '2026-10-31T09:10:00Z',
        ]], 'next' => 'AbCdEfGhIjKlMnOpQr']));
        $html = (string) $this->get('/p/'.self::ID)->assertOk()->getContent();
        $this->assertStringContainsString('<div class="c-body" dir="auto" data-user-content>&lt;img src=x onerror=alert(1)&gt;', $html);
        $this->assertStringNotContainsString('<img', $html);
        $this->assertStringNotContainsString('href="https://evil.example', $html);
        $this->assertStringContainsString('/p/'.self::ID.'/report/c/0199a2b4-0000-7000-8000-000000000001', $html);
        $this->assertStringContainsString('/p/'.self::ID.'/comments/after/AbCdEfGhIjKlMnOpQr', $html);
        $this->assertStringContainsString(self::bracket($this->lang('public.comments.sign_in')), $html);
        [$request] = $this->coreRequests('GET /pastes/'.self::ID.'/comments');
        $this->assertStringEndsWith('?limit=50', $request->url());
    }

    public function test_comment_pages_skip_pastes_without_comments_and_page_by_cursor(): void
    {
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(['comments_enabled' => false]), 'viewer' => self::viewer()]));
        $this->get('/p/'.self::ID.'/comments/after/AbCdEfGhIjKlMnOpQr')->assertStatus(303)->assertRedirect('/p/'.self::ID);
        $this->assertSame([], $this->coreRequests('GET /pastes/'.self::ID.'/comments'));

        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(), 'viewer' => self::viewer()]));
        $this->core('GET /pastes/'.self::ID.'/comments', Http::response(['items' => [], 'next' => null]));
        $this->get('/p/'.self::ID.'/comments/after/AbCdEfGhIjKlMnOpQr')->assertOk();
        [$request] = $this->coreRequests('GET /pastes/'.self::ID.'/comments');
        $this->assertStringEndsWith('?limit=50&after=AbCdEfGhIjKlMnOpQr', $request->url());

        $this->core('GET /pastes/'.self::ID.'/comments', self::coreError(400, 'invalid_cursor'));
        $this->get('/p/'.self::ID.'/comments/after/ZZZZZZZZZZZZZZZZZZ')->assertNotFound();
    }

    public function test_later_comment_pages_of_an_encrypted_paste_carry_the_envelope_to_open_their_comments(): void
    {
        $envelope = 'RFhFMgIBAQ'.str_repeat('A', 40);
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(['encrypted' => true, 'syntax' => 'text', 'title' => '', 'e2e' => ['v' => 2, 'id' => str_repeat('A', 43), 'mode' => 'key_passphrase']]), 'viewer' => self::viewer()]));
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['content' => $envelope]));
        $this->core('GET /pastes/'.self::ID.'/comments', Http::response(['items' => [[
            'id' => '0199a2b4-0000-7000-8000-000000000001', 'paste_id' => self::ID, 'author_id' => '0199a2b4-0000-7000-8000-000000000009',
            'author_name' => 'bob', 'body' => '', 'envelope' => str_repeat('Q', 491), 'status' => 'visible', 'created_at' => '2026-10-31T09:10:00Z',
        ]], 'next' => null]));
        $response = $this->get('/p/'.self::ID.'/comments/after/AbCdEfGhIjKlMnOpQr')->assertOk();
        $html = (string) $response->getContent();
        $this->assertStringContainsString('data-e2e-view data-e2e-mode="key_passphrase"', $html);
        $this->assertMatchesRegularExpression('#<script type="application/json" id="doxland-e2e-envelope"(?: nonce="[^"]*")?>"'.$envelope.'"</script>#', $html);
        $this->assertSame(1, mb_substr_count($html, 'id="doxland-e2e-envelope"'));
        $this->assertStringContainsString('id="doxland-e2e-comments"', $html);
        $this->assertStringContainsString('data-e2e-unlock', $html);
        $this->assertStringNotContainsString('id="e2e-code"', $html);
        $this->assertStringNotContainsString('data-e2e-tools', $html);
        $this->assertStringContainsString("'wasm-unsafe-eval'", (string) $response->headers->get('Content-Security-Policy'));
    }

    /**
     * @param  array<array-key, mixed>  $document
     * @param  array<string, mixed>  $paste
     */
    private function fakeDocument(array $document, array $paste = []): void
    {
        $this->fakeView($paste, self::documentContent($document));
    }

    public function test_a_plain_text_paste_renders_its_document_in_the_auto_view(): void
    {
        $text = "garden notes\nbring the wheelbarrow\n\nsee you at nine\n";
        $this->fakeDocument(self::textDocument($text), ['syntax' => 'text', 'display' => 'auto', 'kind' => 'text', 'lang' => 'en', 'dir' => 'ltr', 'size_bytes' => 52, 'line_count' => 4]);
        $response = $this->get('/p/'.self::ID)->assertOk();

        $document = $this->viewObject($response, 'document', Document::class);
        $this->assertSame(Kind::Text, $document->kind);
        $this->assertCount(2, $document->blocks);
        $response->assertViewHas('view', 'auto');
        $response->assertViewHas('display', 'auto');
        $response->assertViewHas('fallback', null);
        $response->assertViewHas('canonical', null);
        $response->assertViewHas('copyText', $text);
        $response->assertViewHas('viewSwitch', [
            ['view' => 'auto', 'url' => 'http://127.0.0.1/p/'.self::ID, 'current' => true],
            ['view' => 'text', 'url' => 'http://127.0.0.1/p/'.self::ID.'/as/text', 'current' => false],
            ['view' => 'code', 'url' => 'http://127.0.0.1/p/'.self::ID.'/as/code', 'current' => false],
        ]);
        $prefs = $this->viewObject($response, 'codePrefs', CodePrefs::class);
        $this->assertFalse($prefs->wrap);
        $this->assertTrue($prefs->numbers);
        $html = (string) $response->getContent();
        $this->assertStringContainsString('class="doc"', $html);
        $this->assertStringNotContainsString('<table class="paste-code"', $html);
        [$request] = $this->coreRequests('GET /pastes/'.self::ID.'/view');
        $this->assertSame(self::CORE.'/internal/v1/pastes/'.self::ID.'/view', $request->url());
    }

    public function test_the_as_routes_ask_core_for_their_view_and_point_search_engines_at_the_paste(): void
    {
        $text = "def f():\n    return 1\n";
        $this->fakeDocument(self::textDocument($text, ['view' => 'text']), ['size_bytes' => 22, 'line_count' => 2]);
        $response = $this->get('/p/'.self::ID.'/as/text')->assertOk();
        [$request] = $this->coreRequests('GET /pastes/'.self::ID.'/view');
        $this->assertSame(self::CORE.'/internal/v1/pastes/'.self::ID.'/view?as=text', $request->url());
        $response->assertViewHas('view', 'text');
        $response->assertViewHas('display', 'code');
        $response->assertViewHas('canonical', 'http://127.0.0.1/p/'.self::ID);
        $response->assertViewHas('viewSwitch', [
            ['view' => 'code', 'url' => 'http://127.0.0.1/p/'.self::ID, 'current' => false],
            ['view' => 'text', 'url' => 'http://127.0.0.1/p/'.self::ID.'/as/text', 'current' => true],
        ]);
        $html = (string) $response->getContent();
        $this->assertStringContainsString('<meta name="robots" content="noindex, follow">', $html);
        $this->assertStringContainsString('<link rel="canonical" href="http://127.0.0.1/p/'.self::ID.'">', $html);

        $this->fakeDocument(self::codeDocument($text), ['size_bytes' => 22, 'line_count' => 2]);
        $this->get('/p/'.self::ID.'/as/code')->assertStatus(301)->assertRedirect('http://127.0.0.1/p/'.self::ID);
    }

    public function test_view_segments_outside_the_closed_list_are_not_found(): void
    {
        foreach (['auto', 'CODE', 'html', 'text%20', 'code/x', 'tex'] as $view) {
            $this->get('/p/'.self::ID.'/as/'.$view)->assertNotFound();
            $this->get('/p/'.self::ID.'/rev/2/as/'.$view)->assertNotFound();
        }
        $this->assertSame([], $this->coreRequests('GET /pastes/'.self::ID.'/view'));
    }

    public function test_encrypted_pastes_never_redirect_between_views(): void
    {
        $envelope = '{"v":1,"kdf":"none","salt":"wMHCw8TFxsfIycrLzM3Ozw","iv":"4OHi4-Tl5ufo6err","ct":"AAAA"}';
        $this->fakeView(['encrypted' => true, 'syntax' => 'text', 'display' => 'auto'], ['mode' => 'encrypted', 'envelope' => $envelope]);
        foreach (['text', 'code'] as $view) {
            $response = $this->get('/p/'.self::ID.'/as/'.$view)->assertOk();
            $response->assertViewHas('view', $view);
            $response->assertViewHas('document', null);
            $response->assertViewHas('copyText', null);
            $this->assertCount(3, $this->viewArray($response, 'viewSwitch'));
        }
    }

    public function test_a_document_that_fails_validation_renders_the_plain_fallback(): void
    {
        $text = "hello <b>world</b>\n";
        $hostile = self::patched(self::textDocument($text), 'blocks.0.lines.0', [['t', 'hello'], ['raw', '<script>alert(1)</script>']]);
        $this->fakeDocument($hostile, ['syntax' => 'text', 'display' => 'auto', 'size_bytes' => 19]);
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste(), 'content' => $text, 'etag' => null]));
        $logged = [];
        Log::listen(static function (MessageLogged $event) use (&$logged): void {
            $logged[] = [$event->message, $event->context['kind'] ?? null, $event->context['code'] ?? null];
        });

        $response = $this->get('/p/'.self::ID)->assertOk();
        $response->assertViewHas('document', null);
        $fallback = $this->viewObject($response, 'fallback', ViewContent::class);
        $this->assertSame([[['tx', 'hello <b>world</b>']]], $fallback->lines);
        $response->assertViewHas('copyText', $text);
        $html = (string) $response->getContent();
        $this->assertStringNotContainsString('<script>alert(1)', $html);
        $this->assertStringNotContainsString('<b>world</b>', $html);
        $this->assertContains(['core document refused', 'document_refused', 'span'], $logged);
        [$content] = $this->coreRequests('GET /pastes/'.self::ID.'/content');
        $this->assertSame(self::CORE.'/internal/v1/pastes/'.self::ID.'/content', $content->url());
    }

    public function test_a_document_for_another_view_is_not_used(): void
    {
        $text = "plain words\n";
        $this->fakeDocument(self::codeDocument($text, 'text'), ['syntax' => 'text', 'display' => 'auto', 'size_bytes' => 12]);
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste(), 'content' => $text, 'etag' => null]));
        $response = $this->get('/p/'.self::ID)->assertOk();
        $response->assertViewHas('document', null);
        $this->assertNotNull($response->viewData('fallback'));
    }

    public function test_a_refused_document_of_a_burned_paste_fails_closed_and_keeps_the_grant(): void
    {
        $grant = 'vg1.'.(time() + 60).'.1.'.str_repeat('G', 43);
        $hostile = self::patched(self::textDocument("x\n"), 'v', 2);
        $this->fakeDocument($hostile, ['burn_after_read' => true, 'comments_enabled' => false, 'consumed' => true, 'syntax' => 'text', 'display' => 'auto']);
        $response = $this->withCookie(ViewGrants::COOKIE, $grant)->get('/p/'.self::ID)->assertStatus(503);
        $this->assertSame([], $response->headers->getCookies());
        $this->assertSame([], $this->coreRequests('GET /pastes/'.self::ID.'/content'));
    }

    public function test_copy_text_is_read_from_core_when_the_document_cannot_rebuild_it(): void
    {
        $text = "# title\n\nsome *notes*\n";
        $document = self::textDocument($text, ['kind' => 'markdown']);
        $this->fakeDocument($document, ['syntax' => 'text', 'display' => 'auto', 'size_bytes' => 22]);
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste(), 'content' => $text, 'etag' => null]));
        $this->get('/p/'.self::ID)->assertOk()->assertViewHas('copyText', $text);

        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste(), 'content' => $text.'changed meanwhile', 'etag' => null]));
        $this->get('/p/'.self::ID)->assertOk()->assertViewHas('copyText', null);

        $this->core('GET /pastes/'.self::ID.'/content', self::coreError(503, 'unavailable'));
        $this->get('/p/'.self::ID)->assertOk()->assertViewHas('copyText', null);
    }

    public function test_copy_text_keeps_carriage_returns_and_needs_matching_sizes(): void
    {
        $text = "one\r\ntwo\r\n";
        $document = self::patched(self::patched(self::patched(self::textDocument("one\ntwo\n"), 'stats.bytes', 10), 'stats.chars', 10), 'observations.line_endings', 'crlf');
        $this->fakeDocument($document, ['syntax' => 'text', 'display' => 'auto', 'size_bytes' => 10]);
        $this->get('/p/'.self::ID)->assertOk()->assertViewHas('copyText', $text);
        $this->assertSame([], $this->coreRequests('GET /pastes/'.self::ID.'/content'));

        $this->fakeDocument($document, ['syntax' => 'text', 'display' => 'auto', 'size_bytes' => 11]);
        $this->get('/p/'.self::ID)->assertOk()->assertViewHas('copyText', null);
        $this->assertSame([], $this->coreRequests('GET /pastes/'.self::ID.'/content'));
    }

    public function test_the_code_view_preference_cookie_reaches_the_view(): void
    {
        $this->fakeDocument(self::codeDocument("x = 1\n"), ['size_bytes' => 6]);
        $prefs = $this->viewObject($this->withUnencryptedCookie('doxland_code', 'w1n0')->get('/p/'.self::ID)->assertOk(), 'codePrefs', CodePrefs::class);
        $this->assertTrue($prefs->wrap);
        $this->assertFalse($prefs->numbers);
        foreach (['w2n1', 'W1N0', 'w1n0 ', 'w1', '', 'eyJpdiI6'] as $forged) {
            $this->unencryptedCookies = [];
            $prefs = $this->viewObject($this->withUnencryptedCookie('doxland_code', $forged)->get('/p/'.self::ID)->assertOk(), 'codePrefs', CodePrefs::class);
            $this->assertFalse($prefs->wrap, $forged);
            $this->assertTrue($prefs->numbers, $forged);
        }
    }

    public function test_the_burn_gate_remembers_the_requested_view_and_returns_to_it(): void
    {
        $this->core('GET /pastes/'.self::ID.'/view', self::coreError(409, 'burn_confirmation_required', ['paste' => self::paste(['burn_after_read' => true, 'comments_enabled' => false])]));
        $this->get('/p/'.self::ID.'/as/code')->assertOk()->assertViewIs('paste.burn')->assertViewHas('requestedView', 'code');
        $grant = 'vg1.'.(time() + 60).'.1.'.str_repeat('G', 43);
        $this->core('POST /pastes/'.self::ID.'/consume', Http::response([
            'paste' => self::paste(['burn_after_read' => true, 'comments_enabled' => false, 'consumed' => true]),
            'viewer' => self::viewer(),
            'content' => self::highlighted([[['tx', 'x']]]),
            'grant' => ['token' => $grant, 'expires_at' => gmdate('Y-m-d\TH:i:s\Z', time() + 60), 'views_left' => null],
        ]));
        $this->post('/p/'.self::ID.'/read', ['view' => 'code'])->assertStatus(303)->assertRedirect('/p/'.self::ID.'/as/code');
        $requests = $this->coreRequests('POST /pastes/'.self::ID.'/consume');
        $this->assertSame('code', $this->coreBody($requests[0])['as']);
    }

    public function test_rendered_views_are_counted_per_view(): void
    {
        $connection = new class extends Connection
        {
            /** @var list<array{0: string, 1: array<array-key, mixed>}> */
            public array $calls = [];

            /** @param array<array-key, mixed> $parameters */
            public function command($method, array $parameters = []): int
            {
                $this->calls[] = [$method, $parameters];

                return 1;
            }

            /**
             * @param  array<array-key, mixed>|string  $channels
             * @param  Closure(mixed): void  $callback
             */
            public function createSubscription($channels, Closure $callback, $method = 'subscribe'): void {}
        };
        $this->app->instance('redis', new class($connection) implements RedisFactory
        {
            public function __construct(private readonly Connection $connection) {}

            public function connection($name = null): Connection
            {
                return $this->connection;
            }
        });
        $this->fakeDocument(self::codeDocument("x = 1\n"), ['size_bytes' => 6]);
        $this->get('/p/'.self::ID)->assertOk();
        $this->fakeDocument(self::textDocument("x = 1\n", ['view' => 'text']), ['size_bytes' => 6]);
        $this->get('/p/'.self::ID.'/as/text')->assertOk();
        $counted = [];
        $writes = 0;
        foreach ($connection->calls as [$method, $arguments]) {
            $pairs = match ($method) {
                'hincrby' => array_slice($arguments, 1),
                'eval' => array_slice($arguments, 3),
                default => [],
            };
            $writes += $pairs === [] ? 0 : 1;
            for ($i = 0; $i + 1 < count($pairs); $i += 2) {
                if (is_string($pairs[$i]) && str_starts_with($pairs[$i], 'doxland_web_paste_views_total')) {
                    $counted[] = [$pairs[$i], $pairs[$i + 1]];
                }
            }
        }
        $this->assertSame([
            ['doxland_web_paste_views_total{view="code"}', 1],
            ['doxland_web_paste_views_total{view="text"}', 1],
        ], $counted);
        $this->assertSame(2, $writes);
    }

    /** @param TestResponse<Response> $response */
    private static function grantCookie(TestResponse $response): Cookie
    {
        foreach ($response->headers->getCookies() as $cookie) {
            if ($cookie->getName() === ViewGrants::COOKIE) {
                return $cookie;
            }
        }
        self::fail('no grant cookie');
    }
}
