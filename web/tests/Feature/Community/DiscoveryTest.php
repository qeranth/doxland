<?php

declare(strict_types=1);

namespace Tests\Feature\Community;

use App\Core\Data\BestWeek;
use App\Core\Data\PasteMeta;
use App\Http\Controllers\Public\BrowseController;
use App\Http\Middleware\PageCache;
use Carbon\CarbonImmutable;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class DiscoveryTest extends TestCase
{
    use FakesCore;

    protected function setUp(): void
    {
        parent::setUp();
        $this->withoutMiddleware(PageCache::class);
    }

    public function test_browse_lists_only_discoverable_pastes_and_pages_by_cursor(): void
    {
        $this->core('GET /discover/recent', Http::response(['items' => [self::paste(['id' => 'Rec000000001'])], 'next' => 'AbCdEfGhIjKlMnOpQr']));
        $response = $this->get('/browse')->assertOk();
        $pastes = $response->viewData('pastes');
        $this->assertIsArray($pastes);
        $this->assertSame(['Rec000000001'], self::ids($pastes));
        $response->assertSee('/browse/after/AbCdEfGhIjKlMnOpQr', false);
        $this->get('/browse/after/AbCdEfGhIjKlMnOpQr')->assertOk();
        $requests = $this->coreRequests('GET /discover/recent');
        $this->assertStringContainsString('after=AbCdEfGhIjKlMnOpQr', $requests[1]->url());

        foreach ([['visibility' => 'unlisted'], ['encrypted' => true, 'title' => '', 'syntax' => 'text'], ['has_password' => true], ['burn_after_read' => true], ['status' => 'hidden']] as $overrides) {
            $this->core('GET /discover/recent', Http::response(['items' => [self::paste(['id' => 'Bad000000001'] + $overrides)], 'next' => null]));
            $this->get('/browse')->assertStatus(503)->assertDontSee('Bad000000001');
        }
    }

    public function test_next_and_random_redirect_to_a_paste_or_back_to_browse(): void
    {
        $this->core('GET /pastes/Ab3dE5gH9jK1/next', Http::response(['id' => 'Nxt000000001']));
        $this->get('/p/Ab3dE5gH9jK1/next')->assertStatus(303)->assertRedirect('/p/Nxt000000001');
        $this->getJson('/p/Ab3dE5gH9jK1/next')->assertOk()->assertExactJson(['next' => '/p/Nxt000000001'])->assertHeader('Cache-Control', 'no-store, private');
        $this->core('GET /pastes/Ab3dE5gH9jK1/next', Http::response(['error' => ['code' => 'not_found', 'message' => 'x']], 404));
        $this->get('/p/Ab3dE5gH9jK1/next')->assertRedirect('/browse');
        $this->getJson('/p/Ab3dE5gH9jK1/next')->assertOk()->assertExactJson(['next' => null]);
        $this->get('/p/bad/next')->assertNotFound();
        $this->core('GET /pastes/Ab3dE5gH9jK1/next', Http::response(['id' => 'javascript:x']));
        $this->get('/p/Ab3dE5gH9jK1/next')->assertStatus(503);

        $this->get('/random')->assertRedirect('/browse');
        $this->core('GET /discover/random', Http::response(['id' => 'Rnd000000001']));
        $this->get('/random')->assertRedirect('/p/Rnd000000001');
    }

    public function test_the_recent_feed_is_small_json_and_rate_limited_per_connection(): void
    {
        $this->core('GET /discover/recent', Http::response(['items' => [self::paste(['id' => 'Rec000000001', 'line_count' => 4])], 'next' => null]));
        $this->getJson('/j/recent')->assertOk()->assertExactJson(['items' => [[
            'id' => 'Rec000000001', 'title' => 'hello world', 'author' => 'alice_01', 'rank' => null, 'at' => '2026-10-31T09:00:00Z', 'lines' => 4,
        ]]]);
        [$request] = $this->coreRequests('GET /discover/recent');
        $this->assertStringContainsString('limit=', $request->url());
        for ($i = 1; $i < 60; $i++) {
            $this->getJson('/j/recent')->assertOk();
        }
        $this->getJson('/j/recent')->assertStatus(429)->assertJsonPath('error.code', 'rate_limited')->assertHeader('Retry-After');
        $this->assertCount(60, $this->coreRequests('GET /discover/recent'));
    }

    public function test_a_peek_shows_a_few_lines_or_nothing(): void
    {
        $this->core('GET /pastes/Ab3dE5gH9jK1/peek', Http::response([
            'id' => 'Ab3dE5gH9jK1', 'title' => '<b>t</b>', 'author' => 'alice_01', 'rank' => 'rich', 'created_at' => '2026-10-31T09:00:00Z', 'lines' => 40,
            'head' => ['line one', '<script>x</script>'],
        ]));
        $this->getJson('/j/peek/Ab3dE5gH9jK1')->assertOk()->assertJsonPath('id', 'Ab3dE5gH9jK1')->assertJsonPath('head.1', '<script>x</script>')
            ->assertHeader('Content-Type', 'application/json');
        $this->core('GET /pastes/Ab3dE5gH9jK1/peek', Http::response(['error' => ['code' => 'not_found', 'message' => 'x']], 404));
        $this->getJson('/j/peek/Ab3dE5gH9jK1')->assertNotFound()->assertJsonPath('error.code', 'not_found')->assertJsonStructure(['error' => ['code', 'message']]);
        $this->core('GET /pastes/Ab3dE5gH9jK1/peek', Http::response([
            'id' => 'Other0000001', 'title' => '', 'author' => null, 'rank' => null, 'created_at' => '2026-10-31T09:00:00Z', 'lines' => 1, 'head' => [],
        ]));
        $this->getJson('/j/peek/Ab3dE5gH9jK1')->assertStatus(503);
        $this->core('GET /pastes/Ab3dE5gH9jK1/peek', Http::response([
            'id' => 'Ab3dE5gH9jK1', 'title' => '', 'author' => null, 'rank' => null, 'created_at' => '2026-10-31T09:00:00Z', 'lines' => 9, 'head' => array_fill(0, 7, 'x'),
        ]));
        $this->getJson('/j/peek/Ab3dE5gH9jK1')->assertStatus(503);
    }

    public function test_the_best_of_the_week_accepts_only_past_or_current_weeks(): void
    {
        $this->travelTo(CarbonImmutable::parse('2026-11-04T12:00:00Z'));
        $current = BrowseController::currentWeek();
        $this->assertSame('2026-w45', $current);
        $this->core('GET /best', Http::response(['week' => '2026-w44', 'state' => 'final', 'computed_at' => '2026-11-02T00:10:00Z', 'items' => [
            ['position' => 2, 'paste' => self::paste(['id' => 'Bst000000002']), 'reactions' => ['heart' => 4], 'score' => 1.5],
            ['position' => 1, 'paste' => self::paste(['id' => 'Bst000000001']), 'reactions' => [], 'score' => 2.25],
        ]]));
        $best = $this->get('/best/2026-w44')->assertOk()->viewData('best');
        $this->assertInstanceOf(BestWeek::class, $best);
        $this->assertSame([1, 2], array_column($best->items, 'position'));
        $this->assertNull($best->items[0]['score']);
        [$request] = $this->coreRequests('GET /best');
        $this->assertStringEndsWith('?week=2026-w44', $request->url());

        $this->get('/best/2026-w46')->assertNotFound();
        $this->get('/best/2026-w60')->assertNotFound();
        $this->get('/best/2026-45')->assertNotFound();
        $this->get('/best/2026-w43')->assertNotFound();
        $this->assertCount(2, $this->coreRequests('GET /best'));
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
