<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Core\Data\DiscoverHome;
use App\Core\Data\PasteMeta;
use App\Core\Data\SearchHit;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\Support\ReadsViews;
use Tests\TestCase;

final class ListingsTest extends TestCase
{
    use FakesCore;
    use ReadsViews;

    public function test_home_shows_staff_notes_and_discovery_sections(): void
    {
        $this->core('GET /feed/home', Http::response([
            'pinned' => [
                self::paste(['id' => 'Pin000000001', 'title' => 'read this before posting', 'pinned' => true, 'views' => 9120]),
                self::paste(['id' => 'Pin000000002', 'title' => 'not pinned', 'pinned' => false]),
                self::paste(['id' => 'Pin000000003', 'title' => 'locked', 'pinned' => true, 'has_password' => true, 'visibility' => 'unlisted']),
            ],
            'recent' => [],
        ]));
        $this->core('GET /discover/home', Http::response([
            'recent' => [self::paste(['id' => 'Rec000000001', 'title' => '', 'owner_id' => null, 'owner_name' => null, 'comment_count' => 2])],
            'trending' => [self::paste(['id' => 'Tre000000001'])],
            'best' => [],
            'contest' => ['week' => '2026-w45', 'theme' => 'lighthouse', 'state' => 'entry', 'closes_at' => '2026-11-08T23:59:59Z'],
        ]));
        $response = $this->get('/');
        $response->assertOk();
        $notes = $response->viewData('staffNotes');
        $this->assertIsArray($notes);
        $this->assertSame(['Pin000000001'], self::ids($notes));
        $home = $response->viewData('home');
        $this->assertInstanceOf(DiscoverHome::class, $home);
        $this->assertSame(['Rec000000001'], self::ids($home->recent));
        $this->assertSame(['Tre000000001'], self::ids($home->trending));
        $this->assertSame('2026-w45', $home->contest['week'] ?? null);
        $html = (string) $response->getContent();
        $this->assertStringContainsString('read this before posting', $html);
        $this->assertStringNotContainsString('not pinned', $html);
        $this->assertStringContainsString('<html lang="en" dir="ltr"', $html);
        $this->assertStringContainsString('<a class="skip" href="#main">', $html);
        $this->assertStringContainsString('href="http://127.0.0.1/login"', $html);
        $response->assertViewHas('formToken')->assertViewHas('powRequired', true);
        $this->assertStringContainsString("'wasm-unsafe-eval'", (string) $response->headers->get('Content-Security-Policy'));
    }

    public function test_home_names_the_paste_of_the_day_and_stays_up_without_it(): void
    {
        $this->core('GET /feed/home', Http::response(['pinned' => [], 'recent' => []]));
        $this->core('GET /discover/home', Http::response(['recent' => [], 'trending' => [], 'best' => [], 'contest' => null]));
        $pick = ['day' => '2026-11-08', 'state' => 'picked', 'paste' => self::paste(['id' => 'Day000000001', 'title' => 'tiny <b>server</b>']), 'score' => 9.5, 'head' => ['line one'], 'photo' => null];
        $this->core('GET /today', Http::response(['pick' => $pick]));
        $html = (string) $this->get('/')->assertOk()->getContent();
        $this->assertStringContainsString('<p class="today-line meta">paste of the day: "<bdi dir="auto">tiny &lt;b&gt;server&lt;/b&gt;</bdi>" <a class="act" href="http://127.0.0.1/today">[&nbsp;', $html);
        $this->get('/')->assertOk()->assertSee('today-line', false);
        $this->assertCount(1, $this->coreRequests('GET /today'));
        $this->core('GET /today', Http::response(['pick' => ['day' => '2026-11-08', 'state' => 'none', 'paste' => null, 'score' => null, 'head' => [], 'photo' => null]]));
        Cache::flush();
        $this->get('/')->assertOk()->assertDontSee('today-line', false);
        $this->core('GET /today', Http::response(['error' => ['code' => 'unavailable', 'message' => 'x']], 503));
        Cache::flush();
        $this->get('/')->assertOk()->assertDontSee('today-line', false);
        $this->get('/')->assertOk();
        $this->assertCount(6, $this->coreRequests('GET /today'));
    }

    public function test_home_refuses_undiscoverable_items_and_survives_core_failures(): void
    {
        $this->core('GET /feed/home', Http::failedConnection());
        $this->core('GET /discover/home', Http::response(['recent' => [self::paste(['id' => 'Rec000000001', 'visibility' => 'unlisted'])], 'trending' => [], 'best' => [], 'contest' => null]));
        $response = $this->get('/');
        $response->assertOk()->assertViewHas('staffNotes', []);
        $home = $response->viewData('home');
        $this->assertInstanceOf(DiscoverHome::class, $home);
        $this->assertSame([], $home->recent);
        $this->assertNull($home->contest);

        $this->core('GET /feed/home', Http::response(['pinned' => 'not a list', 'recent' => []]));
        $this->get('/')->assertOk()->assertViewHas('staffNotes', [])->assertDontSee('not a list');

        foreach ([['encrypted' => true], ['has_password' => true], ['burn_after_read' => true], ['status' => 'hidden'], ['max_views' => 5, 'views_left' => 5]] as $overrides) {
            Cache::flush();
            $this->core('GET /discover/home', Http::response(['recent' => [self::paste(['id' => 'Rec000000002'] + $overrides)], 'trending' => [], 'best' => [], 'contest' => null]));
            $home = $this->get('/')->assertOk()->viewData('home');
            $this->assertInstanceOf(DiscoverHome::class, $home);
            $this->assertSame([], $home->recent, (string) json_encode($overrides));
        }
    }

    public function test_archive_pages_by_cursor(): void
    {
        $this->core('GET /archive', Http::response(['items' => [self::paste()], 'next' => 'AbCdEfGhIjKlMnOpQr']));
        $this->get('/archive')->assertOk()->assertSee('/archive/after/AbCdEfGhIjKlMnOpQr', false)->assertDontSee(self::bracket($this->lang('common.lists.first')), false);
        $this->get('/archive/after/AbCdEfGhIjKlMnOpQr')->assertOk()->assertSee(self::bracket($this->lang('common.lists.first')), false);
        $requests = $this->coreRequests('GET /archive');
        $this->assertStringEndsWith('/internal/v1/archive?limit=50', $requests[0]->url());
        $this->assertStringEndsWith('/internal/v1/archive?limit=50&after=AbCdEfGhIjKlMnOpQr', $requests[1]->url());

        $this->core('GET /archive', self::coreError(400, 'invalid_cursor'));
        $this->get('/archive/after/ZZZZZZZZZZZZZZZZZZ')->assertNotFound();
    }

    public function test_search_posts_redirect_to_clean_urls(): void
    {
        $this->post('/search', ['q' => "  nginx   /proxy\\ notes \x01"])->assertStatus(303)->assertRedirect('/search/nginx%20proxy%20notes');
        $this->post('/search', ['q' => 'şifre ara'])->assertRedirect('/search/%C5%9Fifre%20ara');
        $this->post('/search', ['q' => 'x'])->assertStatus(422)->assertViewIs('search.form')->assertSee($this->lang('public.errors.search_query'));
        $this->post('/search', ['q' => str_repeat('y', 101)])->assertStatus(422)->assertViewIs('search.form');
        $this->post('/search', [])->assertStatus(422)->assertViewIs('search.form');
        $this->assertSame([], $this->coreRequests('GET /search'));
    }

    public function test_search_results_and_pagination(): void
    {
        $this->core('GET /search', Http::response(['query' => 'şifre ara', 'mode' => 'fts', 'items' => [self::paste(['title' => 'şifre notları', 'snippet' => [['t', 'yeni '], ['m', 'şifre'], ['t', ' listesi']], 'match' => 'fts'])], 'next' => 'AbCdEfGhIjKlMnOpQr']));
        $response = $this->get('/search/%C5%9Fifre%20ara');
        $response->assertOk()->assertSee('şifre ara')->assertSee('şifre notları');
        $response->assertSee('/search/%C5%9Fifre%20ara/after/AbCdEfGhIjKlMnOpQr', false);
        $response->assertSee('<meta name="robots" content="noindex, follow">', false);
        $this->assertSame('fts', $response->viewData('mode'));
        $hits = $response->viewData('hits');
        $this->assertIsArray($hits);
        $this->assertCount(1, $hits);
        $this->assertInstanceOf(SearchHit::class, $hits[0]);
        $this->assertSame('yeni şifre listesi', $hits[0]->snippet?->text());
        [$request] = $this->coreRequests('GET /search');
        $this->assertStringEndsWith('/internal/v1/search?q=%C5%9Fifre%20ara&limit=20', $request->url());

        $this->get('/search/%C5%9Fifre%20ara/after/AbCdEfGhIjKlMnOpQr')->assertOk();
        $this->assertStringEndsWith('&after=AbCdEfGhIjKlMnOpQr', $this->coreRequests('GET /search')[1]->url());
    }

    public function test_search_paths_are_canonical(): void
    {
        $this->get('/search/foo%20%20bar')->assertStatus(301)->assertRedirect('/search/foo%20bar');
        $this->get('/search/x')->assertNotFound();
        $this->get('/search/'.str_repeat('z', 101))->assertNotFound();
        $this->assertSame([], $this->coreRequests('GET /search'));

        $this->core('GET /search', self::coreError(422, 'validation_failed', ['fields' => ['q' => ['invalid']]]));
        $guest = $this->get('/search/ok%20query')->assertStatus(422)->assertViewIs('search.form')->assertSee($this->lang('public.errors.search_query'));
        $this->assertSame([], $guest->headers->getCookies());
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->actingAs(self::user())->get('/search/ok%20query')->assertStatus(303)->assertRedirect('/search')->assertSessionHasErrors('q');
    }

    public function test_docs_and_legal_pages_render_in_both_languages(): void
    {
        foreach (['/docs/api' => 'api keys', '/docs/cli' => 'DOXLAND_API_KEY', '/tos' => 'doxing', '/privacy' => 'ip addresses', '/contact' => 'abuse@doxland.test'] as $path => $text) {
            $this->get($path)->assertOk()->assertSee($text);
        }
        foreach (['/docs/api' => 'api anahtarları', '/docs/cli' => 'çıkış kodları', '/tos' => 'ifşa', '/privacy' => 'ip adresleri', '/contact' => 'neler eklenmeli'] as $path => $text) {
            $this->withHeader('Accept-Language', 'tr')->get($path)->assertOk()->assertSee($text)->assertSee('<html lang="tr" dir="ltr"', false);
        }
        $this->flushHeaders();
        config(['doxland.contact_email' => 'not an email']);
        Cache::flush();
        $this->get('/contact')->assertOk()->assertSee('not configured');
    }

    public function test_hostile_titles_and_rtl_text_are_escaped_and_isolated_in_tables(): void
    {
        $this->core('GET /archive', Http::response(['items' => [
            self::paste(['title' => '<script>alert(1)</script>']),
            self::paste(['id' => 'Rtl000000001', 'title' => "\u{202E}gnp.exe \u{200B}مرحبا"]),
            self::paste(['id' => 'Img000000001', 'title' => '"><img src=x onerror=alert(1)>']),
        ], 'next' => null]));
        $html = (string) $this->get('/archive')->getContent();
        $this->assertStringNotContainsString('<script>alert', $html);
        $this->assertStringNotContainsString('<img', $html);
        $this->assertStringContainsString('<bdi>&lt;script&gt;alert(1)&lt;/script&gt;</bdi>', $html);
        $this->assertStringContainsString('<bdi>&quot;&gt;&lt;img src=x onerror=alert(1)&gt;</bdi>', $html);
        $this->assertStringContainsString("<bdi>gnp.exe \u{200B}مرحبا</bdi>", $html);
        $this->assertStringNotContainsString("\u{202E}", $html);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function kinded(string $kind, array $overrides = []): array
    {
        return self::paste(['kind' => $kind, 'lang' => 'en', 'dir' => 'ltr', 'display' => $kind === 'code' ? 'code' : 'auto', 'syntax' => $kind === 'code' ? 'python' : 'text'] + $overrides);
    }

    public function test_the_archive_filters_by_kind_with_path_segments_and_its_own_cursors(): void
    {
        $this->core('GET /archive', Http::response(['items' => [self::kinded('log')], 'next' => 'AbCdEfGhIjKlMnOpQr']));
        $response = $this->get('/archive/kind/log')->assertOk()->assertViewIs('archive');
        $response->assertViewHas('kind', 'log');
        $response->assertViewHas('next', 'http://127.0.0.1/archive/kind/log/after/AbCdEfGhIjKlMnOpQr');
        $filter = $this->viewArray($response, 'kindFilter');
        $this->assertCount(9, $filter);
        $this->assertSame(['kind' => 'all', 'url' => 'http://127.0.0.1/archive', 'current' => false], $filter[0]);
        $this->assertSame(['kind' => 'log', 'url' => 'http://127.0.0.1/archive/kind/log', 'current' => true], $filter[5]);
        $this->get('/archive/kind/log/after/AbCdEfGhIjKlMnOpQr')->assertOk();
        $requests = $this->coreRequests('GET /archive');
        $this->assertStringEndsWith('/internal/v1/archive?limit=50&kind=log', $requests[0]->url());
        $this->assertStringEndsWith('/internal/v1/archive?limit=50&kind=log&after=AbCdEfGhIjKlMnOpQr', $requests[1]->url());

        Cache::flush();
        $all = $this->get('/archive')->assertOk();
        $all->assertViewHas('kind', null);
        $this->assertSame(['kind' => 'all', 'url' => 'http://127.0.0.1/archive', 'current' => true], $this->viewArray($all, 'kindFilter')[0]);
        $this->assertSame('http://127.0.0.1/archive/after/AbCdEfGhIjKlMnOpQr', $all->viewData('next'));
    }

    public function test_kind_segments_outside_the_closed_list_are_not_found(): void
    {
        foreach (['person', 'Text', 'text%20', 'all', 'dox', 'textx'] as $kind) {
            $this->get('/archive/kind/'.$kind)->assertNotFound();
            $this->get('/search/notes/kind/'.$kind)->assertNotFound();
        }
        $this->get('/archive/kind')->assertNotFound();
        $this->assertSame([], $this->coreRequests('GET /archive'));
        $this->assertSame([], $this->coreRequests('GET /search'));
    }

    public function test_filtered_lists_refuse_pastes_of_another_kind_and_oversized_pages(): void
    {
        $this->core('GET /archive', Http::response(['items' => [self::kinded('text'), self::kinded('code', ['id' => 'Code00000001'])], 'next' => null]));
        $this->get('/archive/kind/text')->assertStatus(503);
        Cache::flush();
        $this->core('GET /archive', Http::response(['items' => [self::paste(['id' => 'Pend00000001'])], 'next' => null]));
        $this->get('/archive/kind/text')->assertStatus(503);
        Cache::flush();
        $this->core('GET /archive', Http::response(['items' => array_fill(0, 51, self::paste()), 'next' => null]));
        $this->get('/archive')->assertStatus(503);

        $hit = static fn (array $paste): array => $paste + ['snippet' => null, 'match' => 'fts'];
        $this->core('GET /search', Http::response(['query' => 'notes', 'mode' => 'fts', 'items' => [$hit(self::kinded('diff'))], 'next' => null]));
        $this->get('/search/notes/kind/text')->assertStatus(503);
        $this->core('GET /search', Http::response(['query' => 'notes', 'mode' => 'fts', 'items' => array_fill(0, 21, $hit(self::paste())), 'next' => null]));
        $this->get('/search/notes')->assertStatus(503);
    }

    public function test_search_kind_filters_keep_their_segment_through_posts_redirects_and_pages(): void
    {
        $this->post('/search', ['q' => ' grocery   list ', 'kind' => 'text'])->assertStatus(303)->assertRedirect('/search/grocery%20list/kind/text');
        $this->post('/search', ['q' => 'grocery list', 'kind' => 'all'])->assertRedirect('/search/grocery%20list');
        $this->post('/search', ['q' => 'grocery list', 'kind' => 'person'])->assertRedirect('/search/grocery%20list');
        $this->post('/search', ['q' => 'grocery list'])->assertRedirect('/search/grocery%20list');
        $this->post('/search', ['q' => 'g', 'kind' => 'text'])->assertStatus(422)->assertViewIs('search.form')->assertSee($this->lang('public.errors.search_query'));

        $this->get('/search/grocery%20%20list/kind/text')->assertStatus(301)->assertRedirect('/search/grocery%20list/kind/text');
        $this->get('/search/grocery%20%20list/kind/text/after/AbCdEfGhIjKlMnOpQr')->assertStatus(301)->assertRedirect('/search/grocery%20list/kind/text');
        $this->assertSame([], $this->coreRequests('GET /search'));

        $hit = self::kinded('text') + ['snippet' => null, 'match' => 'fts'];
        $this->core('GET /search', Http::response(['query' => '100% ?#', 'mode' => 'fts', 'items' => [$hit], 'next' => 'AbCdEfGhIjKlMnOpQr']));
        $response = $this->get('/search/100%25%20%3F%23/kind/text')->assertOk()->assertViewIs('search.results');
        $response->assertViewHas('kind', 'text');
        $response->assertViewHas('next', 'http://127.0.0.1/search/100%25%20%3F%23/kind/text/after/AbCdEfGhIjKlMnOpQr');
        $filter = $this->viewArray($response, 'kindFilter');
        $this->assertSame(['kind' => 'all', 'url' => 'http://127.0.0.1/search/100%25%20%3F%23', 'current' => false], $filter[0]);
        $this->assertSame(['kind' => 'text', 'url' => 'http://127.0.0.1/search/100%25%20%3F%23/kind/text', 'current' => true], $filter[1]);
        $this->get('/search/100%25%20%3F%23/kind/text/after/AbCdEfGhIjKlMnOpQr')->assertOk();
        $requests = $this->coreRequests('GET /search');
        $this->assertStringEndsWith('/internal/v1/search?q=100%25%20%3F%23&limit=20&kind=text', $requests[0]->url());
        $this->assertStringEndsWith('/internal/v1/search?q=100%25%20%3F%23&limit=20&kind=text&after=AbCdEfGhIjKlMnOpQr', $requests[1]->url());

        $this->core('GET /search', self::coreError(400, 'invalid_cursor'));
        $this->get('/search/notes/kind/text/after/ZZZZZZZZZZZZZZZZZZ')->assertNotFound();
        $this->get('/search')->assertOk()->assertViewHas('kind', null);
    }

    /** @return list<string> */
    private static function ids(mixed $pastes): array
    {
        $ids = [];
        foreach (is_array($pastes) ? $pastes : [] as $paste) {
            $ids[] = $paste instanceof PasteMeta ? $paste->id : '';
        }

        return $ids;
    }
}
