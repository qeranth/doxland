<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use App\Console\Commands\QrVectors;
use App\Http\Controllers\Public\FeedController;
use App\Http\Middleware\SecurityHeaders;
use App\Models\User;
use App\Support\CodePrefs;
use App\Support\Qr\QrRender;
use App\View\Text;
use DOMDocument;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Http\Client\Request;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\Http;
use Illuminate\Testing\PendingCommand;
use InvalidArgumentException;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\Support\ReadsViews;
use Tests\TestCase;

final class FeedsEmbedsQrTest extends TestCase
{
    use FakesCore;
    use ReadsViews;
    use RefreshDatabase;

    private const ID = 'Ab3dE5gH9jK1';

    public function test_the_recent_feed_is_well_formed_escaped_and_free_of_content(): void
    {
        $this->core('GET /archive', Http::response(['items' => [
            self::paste(['title' => "a <b> & \"q\" ]]> \x01 \u{202E}evil \u{FFFE} עברית", 'syntax' => 'python', 'size_bytes' => 2048, 'line_count' => 3, 'updated_at' => '2026-10-31T11:00:00Z', 'revision' => 2, 'revision_changes' => ['content']]),
            self::paste(['id' => 'Unlisted0001', 'visibility' => 'unlisted', 'title' => 'unlisted secret']),
            self::paste(['id' => 'Hidden000001', 'status' => 'hidden', 'title' => 'hidden one']),
            self::paste(['id' => 'Consumed0001', 'burn_after_read' => true, 'consumed' => true, 'title' => 'burned one']),
            self::paste(['id' => 'Encrypted001', 'encrypted' => true, 'syntax' => 'text', 'title' => '', 'owner_id' => null, 'owner_name' => null]),
        ], 'next' => null]));
        $response = $this->withHeader('Accept-Language', 'en')->get('/feed/recent.atom');
        $response->assertOk();
        $xml = (string) $response->getContent();
        $document = new DOMDocument;
        $this->assertTrue($document->loadXML($xml, LIBXML_NONET));
        $root = $document->documentElement;
        $this->assertNotNull($root);
        $this->assertSame('http://www.w3.org/2005/Atom', $root->namespaceURI);
        $this->assertSame('en', $root->getAttribute('xml:lang'));
        $titles = [];
        foreach ($document->getElementsByTagName('entry') as $entry) {
            $title = $entry->getElementsByTagName('title')->item(0);
            $this->assertNotNull($title);
            $titles[] = $title->textContent;
        }
        $this->assertCount(2, $titles);
        $this->assertSame("a <b> & \"q\" ]]> evil \u{FFFD} עברית", $titles[0]);
        $this->assertSame(Text::get('common.feeds.untitled'), $titles[1]);
        $this->assertStringNotContainsString('unlisted secret', $xml);
        $this->assertStringNotContainsString('hidden one', $xml);
        $this->assertStringNotContainsString('burned one', $xml);
        $this->assertStringNotContainsString("\u{202E}", $xml);
        $this->assertStringNotContainsString('<content', $xml);
        $this->assertStringContainsString('<id>tag:127.0.0.1,2026:paste/'.self::ID.'</id>', $xml);
        $this->assertStringContainsString('<link rel="alternate" type="text/html" href="http://127.0.0.1/p/'.self::ID.'"/>', $xml);
        $this->assertStringContainsString('<updated>2026-10-31T11:00:00Z</updated>', $xml);
        $this->assertStringContainsString('<published>2026-10-31T09:00:00Z</published>', $xml);
        $this->assertStringContainsString('<category term="python" label="Python"/>', $xml);
        $this->assertStringContainsString('<generator>doxland</generator>', $xml);
        $this->assertStringContainsString(Text::get('common.feeds.marks.encrypted'), $xml);

        $response->assertHeader('Content-Type', 'application/atom+xml; charset=utf-8');
        $response->assertHeader('Content-Security-Policy', SecurityHeaders::FEED_POLICY);
        $response->assertHeader('X-Content-Type-Options', 'nosniff');
        $response->assertHeader('Cross-Origin-Resource-Policy', 'same-origin');
        $response->assertHeader('Referrer-Policy', 'no-referrer');
        $response->assertHeader('Cache-Control', 'max-age=300, public');
        $response->assertHeader('Vary', 'Accept-Language');
        $response->assertHeader('Content-Language', 'en');
        $response->assertHeader('Last-Modified', 'Sat, 31 Oct 2026 11:00:00 GMT');
        $response->assertHeader('ETag', '"'.FeedController::etag($xml).'"');
        $response->assertHeaderMissing('Set-Cookie');
        $this->assertSame([], $response->headers->getCookies());
    }

    public function test_feeds_answer_conditional_requests_and_cache_their_body(): void
    {
        $this->core('GET /archive', Http::response(['items' => [self::paste()], 'next' => null]));
        $first = $this->get('/feed/recent.atom')->assertOk();
        $etag = (string) $first->headers->get('ETag');
        $this->get('/feed/recent.atom', ['If-None-Match' => 'W/'.$etag])->assertStatus(304)->assertHeader('ETag', $etag);
        $this->get('/feed/recent.atom', ['If-None-Match' => '"other"'])->assertOk();
        $this->get('/feed/recent.atom', ['If-Modified-Since' => 'Sun, 01 Nov 2026 00:00:00 GMT'])->assertStatus(304);
        $this->get('/feed/recent.atom', ['If-Modified-Since' => 'Fri, 30 Oct 2026 00:00:00 GMT'])->assertOk();
        $this->call('HEAD', '/feed/recent.atom')->assertOk()->assertHeader('ETag', $etag);
        $this->assertCount(1, $this->coreRequests('GET /archive'));
    }

    public function test_feed_bodies_are_sealed_in_the_cache(): void
    {
        $title = 'a title only the feed shows';
        $this->core('GET /archive', Http::response(['items' => [self::paste(['title' => $title])], 'next' => null]));
        $xml = (string) $this->get('/feed/recent.atom')->assertOk()->getContent();
        $this->assertStringContainsString($title, $xml);
        $stored = Cache::get(FeedController::cacheKey('recent', '/feed/recent.atom', 'en', 'http://127.0.0.1'));
        $this->assertIsString($stored);
        $this->assertMatchesRegularExpression('/\A[0-9]+\.[A-Za-z0-9_-]+\z/', $stored);
        $this->assertStringNotContainsString($title, $stored);
    }

    public function test_feeds_ignore_the_session_and_the_locale_cookie(): void
    {
        $this->core('GET /archive', Http::response(['items' => [], 'next' => null]));
        $response = $this->withCookie('doxland_locale', 'tr')->withHeader('Accept-Language', 'en')->get('/feed/recent.atom')->assertOk();
        $this->assertStringContainsString('xml:lang="en"', (string) $response->getContent());
        $this->assertStringContainsString('<updated>2026-01-01T00:00:00Z</updated>', (string) $response->getContent());
        $response->assertHeader('Vary', 'Accept-Language');
        $this->assertSame([], $response->headers->getCookies());
        [$request] = $this->coreRequests('GET /archive');
        $this->assertSame('anon', self::header($request, 'X-Doxland-Actor'));
    }

    public function test_user_and_collection_feeds(): void
    {
        $user = new User;
        $user->forceFill(['username' => 'alice_01', 'password' => 'tangerine-orbit-7731', 'role' => 'user', 'locale' => 'en'])->save();
        $user->refresh();
        $this->get('/u/nobody_here/feed.atom')->assertNotFound()->assertHeader('Content-Type', 'text/plain; charset=utf-8');
        $this->core('GET /users/'.$user->id.'/pastes', Http::response(['items' => [self::paste(['owner_id' => $user->id]), self::paste(['id' => 'Foreign00001'])], 'next' => null]));
        $xml = (string) $this->get('/u/alice_01/feed.atom')->assertOk()->getContent();
        $this->assertStringContainsString('tag:127.0.0.1,2026:feed/user/alice_01', $xml);
        $this->assertStringNotContainsString('Foreign00001', $xml);

        $this->core('GET /collections/Co11ection01', fn (Request $request) => Http::response([
            'collection' => self::collection(['visibility' => 'unlisted', 'owner_id' => $user->id]),
            'viewer' => ['is_owner' => false, 'is_staff' => false, 'can_report' => true],
            'items' => [
                ['position' => 1, 'paste_id' => 'Own000000001', 'note' => '', 'added_at' => '2026-10-31T09:00:00Z', 'paste' => self::paste(['id' => 'Own000000001', 'visibility' => 'unlisted', 'owner_id' => $user->id])],
                ['position' => 2, 'paste_id' => 'Other0000001', 'note' => '', 'added_at' => '2026-10-31T09:00:00Z', 'paste' => self::paste(['id' => 'Other0000001', 'visibility' => 'unlisted'])],
            ],
            'page' => 1,
            'pages' => 1,
        ]));
        $response = $this->get('/c/Co11ection01/feed.atom')->assertOk();
        $response->assertHeader('Cache-Control', 'max-age=300, private');
        $response->assertHeader('X-Robots-Tag', 'noindex');
        $this->assertStringContainsString('Own000000001', (string) $response->getContent());
        $this->assertStringNotContainsString('Other0000001', (string) $response->getContent());

        $this->core('GET /collections/Pr1vate000001', Http::response([
            'collection' => self::collection(['id' => 'Pr1vate000001', 'visibility' => 'private']),
            'viewer' => ['is_owner' => false, 'is_staff' => false, 'can_report' => false],
            'items' => [], 'page' => 1, 'pages' => 1,
        ]));
        $this->get('/c/Pr1vate000001/feed.atom')->assertNotFound();
        $this->get('/c/Missing00001/feed.atom')->assertNotFound();
    }

    public function test_embeds_are_frameable_cookieless_and_scriptless(): void
    {
        $this->core('GET /pastes/'.self::ID.'/embed', Http::response([
            'paste' => self::paste(),
            'content' => self::highlighted([[['kw', 'def'], ['tx', ' <script>']]]),
            'truncated' => false,
        ]));
        $response = $this->withCookie('doxland_session', 'abc')->withHeader('Accept-Language', 'en')->get('/p/'.self::ID.'/embed');
        $response->assertOk();
        $response->assertHeader('Content-Security-Policy', SecurityHeaders::EMBED_POLICY);
        $response->assertHeaderMissing('X-Frame-Options');
        $response->assertHeader('Cross-Origin-Resource-Policy', 'cross-origin');
        $response->assertHeader('Referrer-Policy', 'no-referrer');
        $response->assertHeader('X-Robots-Tag', 'noindex');
        $response->assertHeader('Vary', 'Accept-Language');
        $response->assertHeader('Cache-Control', 'max-age=60, public');
        $this->assertSame([], $response->headers->getCookies());
        $html = (string) $response->getContent();
        $this->assertStringNotContainsString('<script', $html);
        $this->assertStringNotContainsString('<form', $html);
        $this->assertStringContainsString('&lt;script&gt;', $html);
        [$request] = $this->coreRequests('GET /pastes/'.self::ID.'/embed');
        $this->assertSame('anon', self::header($request, 'X-Doxland-Actor'));

        Cache::flush();
        $this->core('GET /pastes/'.self::ID.'/embed', Http::response(['paste' => self::paste(['visibility' => 'unlisted']), 'content' => self::highlighted([[['tx', 'x']]]), 'truncated' => false]));
        $this->get('/p/'.self::ID.'/embed')->assertOk()->assertHeader('Cache-Control', 'max-age=60, private');
    }

    public function test_every_non_embeddable_paste_answers_404_with_the_embed_headers(): void
    {
        foreach ([
            self::coreError(409, 'not_embeddable'),
            self::coreError(404, 'not_found'),
            self::coreError(409, 'burn_confirmation_required', ['paste' => self::paste()]),
            Http::response(['paste' => self::paste(['has_password' => true]), 'content' => self::highlighted([[['tx', 'x']]]), 'truncated' => false]),
            Http::response(['paste' => self::paste(['encrypted' => true, 'syntax' => 'text']), 'content' => ['mode' => 'encrypted', 'envelope' => 'x'], 'truncated' => false]),
            Http::response(['paste' => self::paste(['visibility' => 'private']), 'content' => self::highlighted([[['tx', 'x']]]), 'truncated' => false]),
        ] as $answer) {
            Cache::flush();
            $this->core('GET /pastes/'.self::ID.'/embed', $answer);
            $response = $this->get('/p/'.self::ID.'/embed')->assertNotFound()->assertViewIs('embed.error');
            $response->assertHeader('Content-Security-Policy', SecurityHeaders::EMBED_POLICY);
            $response->assertHeader('Cache-Control', 'no-store, private');
            $response->assertHeaderMissing('X-Frame-Options');
        }
        $this->core('GET /pastes/'.self::ID.'/embed', self::coreError(410, 'gone', ['reason' => 'expired']));
        $this->get('/p/'.self::ID.'/embed')->assertStatus(410);
        $this->core('GET /pastes/'.self::ID.'/embed', self::coreError(429, 'rate_limited', ['retry_after' => 9]));
        $this->get('/p/'.self::ID.'/embed')->assertStatus(429)->assertHeader('Retry-After', '9');
        $this->get('/p/'.self::ID.'/embed?x=1')->assertStatus(301);
    }

    public function test_embeds_are_cut_at_their_line_budget(): void
    {
        $text = str_repeat("line\n", 1500);
        $cut = self::patched(self::patched(self::codeDocument(str_repeat("line\n", 1000)), 'stats', self::codeDocument($text)['stats']), 'truncated', true);
        $this->core('GET /pastes/'.self::ID.'/embed', Http::response(['paste' => self::paste(['line_count' => 1500, 'size_bytes' => 7500]), 'content' => self::documentContent($cut), 'truncated' => true]));
        $response = $this->get('/p/'.self::ID.'/embed')->assertOk();
        $response->assertViewHas('truncated', true);
        $response->assertViewHas('shownLines', 1000);
        $response->assertViewHas('fallback', null);
        $response->assertViewHas('viewSwitch', []);
        $this->assertSame(1000, mb_substr_count((string) $response->getContent(), '<tr id="L'));

        Cache::flush();
        $this->core('GET /pastes/'.self::ID.'/embed', Http::response(['paste' => self::paste(['line_count' => 1500, 'size_bytes' => 7500]), 'content' => self::documentContent(self::codeDocument($text)), 'truncated' => false]));
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste(), 'content' => $text, 'etag' => null]));
        $fallback = $this->get('/p/'.self::ID.'/embed')->assertOk();
        $fallback->assertViewHas('document', null);
        $fallback->assertViewHas('truncated', true);
        $fallback->assertViewHas('shownLines', 1000);
        [$request] = $this->coreRequests('GET /pastes/'.self::ID.'/content');
        $this->assertSame('anon', self::header($request, 'X-Doxland-Actor'));

        Cache::flush();
        $this->core('GET /pastes/'.self::ID.'/content', self::coreError(503, 'unavailable'));
        $this->get('/p/'.self::ID.'/embed')->assertStatus(503)->assertViewIs('embed.error');
    }

    public function test_embeds_render_the_document_of_the_default_view_without_preferences(): void
    {
        $this->core('GET /pastes/'.self::ID.'/embed', Http::response([
            'paste' => self::paste(['display' => 'auto', 'syntax' => 'text', 'kind' => 'text', 'lang' => 'en', 'dir' => 'ltr', 'size_bytes' => 6]),
            'content' => self::documentContent(self::textDocument("hello\n")),
            'truncated' => false,
        ]));
        $response = $this->withUnencryptedCookie('doxland_code', 'w1n0')->get('/p/'.self::ID.'/embed')->assertOk();
        $response->assertViewHas('view', 'auto');
        $response->assertViewHas('display', 'auto');
        $prefs = $response->viewData('codePrefs');
        $this->assertInstanceOf(CodePrefs::class, $prefs);
        $this->assertSame('w0n1', $prefs->value());
        $this->assertStringNotContainsString('<table class="paste-code"', (string) $response->getContent());
    }

    public function test_feed_entries_name_the_kind_of_each_paste(): void
    {
        $this->core('GET /archive', Http::response(['items' => [
            self::paste(['id' => 'Text00000001', 'display' => 'auto', 'syntax' => 'text', 'kind' => 'art', 'lang' => 'und', 'dir' => 'ltr', 'size_bytes' => 10, 'line_count' => 2]),
            self::paste(['id' => 'Code00000001', 'display' => 'code', 'syntax' => 'python', 'kind' => 'code', 'lang' => 'und', 'dir' => 'ltr']),
            self::paste(['id' => 'Pend00000001', 'display' => 'auto', 'syntax' => 'text']),
        ], 'next' => null]));
        $xml = (string) $this->withHeader('Accept-Language', 'en')->get('/feed/recent.atom')->assertOk()->getContent();
        $document = new DOMDocument;
        $this->assertTrue($document->loadXML($xml, LIBXML_NONET));
        $categories = [];
        $summaries = [];
        foreach ($document->getElementsByTagName('entry') as $entry) {
            $found = [];
            foreach ($entry->getElementsByTagName('category') as $category) {
                $found[] = [$category->getAttribute('term'), $category->getAttribute('scheme'), $category->getAttribute('label')];
            }
            $categories[] = $found;
            $summaries[] = (string) $entry->getElementsByTagName('summary')->item(0)?->textContent;
        }
        $plain = Text::get('public.syntax_text');
        $this->assertSame([
            [['text', '', $plain], ['art', 'http://127.0.0.1/archive/kind', Text::get('public.kinds.art')]],
            [['python', '', 'Python'], ['code', 'http://127.0.0.1/archive/kind', Text::get('public.kinds.code')]],
            [['text', '', $plain]],
        ], $categories);
        $this->assertStringStartsWith(Text::get('public.kinds.art').', ', $summaries[0]);
        $this->assertStringStartsWith('Python, ', $summaries[1]);
        $this->assertStringStartsWith($plain.', ', $summaries[2]);
    }

    public function test_the_share_page_and_the_svg_download(): void
    {
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(), 'viewer' => self::viewer(['embeddable' => true, 'can_fork' => true])]));
        $page = $this->get('/p/'.self::ID.'/qr')->assertOk();
        $this->assertSame(QrRender::encode('http://127.0.0.1/p/'.self::ID)->unicode(), $page->viewData('unicode'));
        $this->assertStringContainsString('<iframe src="http://127.0.0.1/p/'.self::ID.'/embed" title="hello world"', $this->viewText($page, 'snippet'));
        $this->assertFalse($page->viewData('clientQr'));

        $svg = $this->get('/p/'.self::ID.'/qr.svg')->assertOk();
        $svg->assertHeader('Content-Type', 'image/svg+xml; charset=utf-8');
        $svg->assertHeader('Content-Disposition', 'attachment; filename="'.self::ID.'-qr.svg"');
        $svg->assertHeader('Cache-Control', 'no-store, private');
        $svg->assertHeader('Content-Security-Policy', "default-src 'none'; frame-ancestors 'none'; sandbox");
        $body = (string) $svg->getContent();
        $this->assertStringStartsWith('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ', $body);
        $this->assertStringNotContainsString('<script', $body);
        $this->assertStringNotContainsString('<style', $body);
        $this->assertMatchesRegularExpression('/\A<svg [^>]+><rect width="\d+" height="\d+" fill="#fff"\/><path fill="#000" d="(M\d+ \d+h\d+v1h-\d+z)+"\/><\/svg>\z/', $body);

        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(['encrypted' => true, 'syntax' => 'text', 'title' => '']), 'viewer' => self::viewer()]));
        $encrypted = $this->get('/p/'.self::ID.'/qr')->assertOk();
        $this->assertNull($encrypted->viewData('unicode'));
        $this->assertTrue($encrypted->viewData('clientQr'));
        $this->assertNull($encrypted->viewData('snippet'));
        $this->get('/p/'.self::ID.'/qr.svg')->assertNotFound();
    }

    public function test_the_committed_qr_vectors_equal_the_generator(): void
    {
        $this->assertSame(QrVectors::document(), file_get_contents(base_path(QrVectors::PATH)));
        $vectors = QrVectors::vectors();
        $versions = array_unique(array_map(static fn (array $case): int => $case['version'], $vectors['cases']));
        sort($versions);
        $this->assertSame(range(1, 10), $versions);
        $this->assertGreaterThanOrEqual(16, count($vectors['cases']));
        foreach ($vectors['cases'] as $case) {
            $size = 17 + 4 * $case['version'];
            $this->assertCount($size, $case['matrix']);
            $this->assertMatchesRegularExpression('/\A[01]{'.$size.'}\z/', $case['matrix'][0]);
            $this->assertStringStartsWith('1111111', $case['matrix'][0]);
        }
        $command = $this->artisan('doxland:qr-vectors', ['--check' => true]);
        $this->assertInstanceOf(PendingCommand::class, $command);
        $command->assertSuccessful();
    }

    public function test_qr_text_must_be_a_printable_url(): void
    {
        $qr = QrRender::encode('http://a.io');
        $this->assertSame(1, $qr->version);
        $this->assertSame(29, $qr->width());
        $this->assertSame(15, count(explode("\n", $qr->unicode())));
        $this->assertSame(29, count(explode("\n", $qr->ascii())));
        foreach (['javascript:alert(1)', "http://a.io/\u{00E9}", "http://a.io/\n", 'http://'.str_repeat('a', 2050)] as $text) {
            try {
                QrRender::encode($text);
                $this->fail('accepted '.$text);
            } catch (InvalidArgumentException) {
                $this->addToAssertionCount(1);
            }
        }
    }
}
