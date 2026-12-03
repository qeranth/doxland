<?php

declare(strict_types=1);

namespace Tests\Feature\Round7;

use App\Core\Actor;
use App\Core\CoreUnavailable;
use App\Core\Ranks;
use App\Core\StylesApi;
use App\Http\Controllers\Public\LiveController;
use Carbon\CarbonImmutable;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class DiscoveryAndStyleTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    /** @return array<string, mixed> */
    private static function event(int $seq, string $kind = 'posted'): array
    {
        $pasted = in_array($kind, ['posted', 'today'], true);

        return ['seq' => $seq, 'kind' => $kind, 'at' => '2026-11-08T09:00:00Z', 'paste' => $pasted ? self::shown() : null, 'week' => $pasted ? null : '2026-w45', 'theme' => null];
    }

    /** @return array<string, mixed> */
    private static function shown(): array
    {
        return self::pasteJson();
    }

    /** @return array<string, mixed> */
    private static function pick(string $state = 'picked', string $day = '2026-11-08'): array
    {
        return ['day' => $day, 'state' => $state, 'paste' => $state === 'picked' ? self::shown() : null, 'score' => $state === 'none' ? null : 9.5, 'head' => $state === 'picked' ? ['line one', '<script>'] : [], 'photo' => null];
    }

    public function test_the_live_feed_pages_and_polls_with_strict_ordering_and_a_rate_limit(): void
    {
        $this->coreService('GET /live', Http::response(['items' => [self::event(7), self::event(5, 'contest_voting')], 'seq' => 7, 'next' => 'AbCdEfGhIjKlMnOpQr']));
        $page = $this->get('/live')->assertOk()->assertViewHas('seq', 7)->assertViewHas('next', 'http://127.0.0.1/live/after/AbCdEfGhIjKlMnOpQr');
        $this->assertSame([], $page->headers->getCookies());
        $this->get('/live/after/AbCdEfGhIjKlMnOpQr')->assertOk()->assertViewHas('isFirst', false);

        $this->coreService('GET /live', Http::response(['items' => [self::event(9)], 'seq' => 9, 'next' => null]));
        $poll = $this->get('/j/live/after/7')->assertOk()->assertHeader('Cache-Control', 'no-store, private')->assertJsonPath('seq', 9)->assertJsonPath('items.0.seq', 9);
        $item = $poll->json('items.0');
        $this->assertIsArray($item);
        $this->assertSame(['seq', 'kind', 'at', 'week', 'theme', 'paste'], array_keys($item));
        $this->assertStringEndsWith('/live?after_seq=7&limit=50', $this->serviceRequests('core', 'GET /live')[2]->url());
        foreach (['-1', '01', 'x', '1234567890123456789'] as $bad) {
            $this->get('/j/live/after/'.$bad)->assertNotFound();
        }
        $this->coreService('GET /live', Http::response(['items' => [self::event(6)], 'seq' => 9, 'next' => null]));
        $this->get('/j/live/after/8')->assertStatus(503);
        $this->coreService('GET /live', Http::response(['items' => [self::event(11), self::event(12)], 'seq' => 12, 'next' => null]));
        $this->get('/j/live/after/10')->assertStatus(503);
        $this->coreService('GET /live', Http::response(['items' => [['paste' => self::shown()] + self::event(14, 'contest_voting')], 'seq' => 14, 'next' => null]));
        $this->get('/j/live/after/13')->assertStatus(503);
        foreach ([['visibility' => 'unlisted'], ['encrypted' => true], ['status' => 'hidden'], ['burn_after_read' => true]] as $closed) {
            $this->coreService('GET /live', Http::response(['items' => [['paste' => self::pasteJson($closed)] + self::event(16)], 'seq' => 16, 'next' => null]));
            $this->get('/j/live/after/15')->assertStatus(503);
        }

        $this->coreService('GET /live', Http::response(['items' => [], 'seq' => 9, 'next' => null]));
        $limit = $this->metric('doxland_web_discover_total', ['action' => 'live_poll', 'result' => 'limited']);
        for ($seq = 100; $seq < 100 + LiveController::POLL_PER_MINUTE; $seq++) {
            $this->get('/j/live/after/'.$seq);
        }
        $this->get('/j/live/after/99')->assertStatus(429)->assertJsonPath('error.code', 'rate_limited')->assertHeader('Retry-After');
        $this->assertGreaterThan($limit, $this->metric('doxland_web_discover_total', ['action' => 'live_poll', 'result' => 'limited']));
    }

    public function test_the_paste_of_the_day_handles_picked_none_and_bad_days(): void
    {
        $this->travelTo(CarbonImmutable::parse('2026-11-08T12:00:00Z'));
        $this->coreService('GET /today', Http::response(['pick' => self::pick()]));
        $this->get('/today')->assertOk()->assertDontSee('<script>', false)->assertSee('&lt;script&gt;', false);
        $this->coreService('GET /today', Http::response(['pick' => null]));
        Cache::flush();
        $this->get('/today')->assertOk();
        $this->coreService('GET /today/2026-11-01', Http::response(['pick' => self::pick('removed', '2026-11-01')]));
        $this->get('/today/2026-11-01')->assertOk();
        $this->coreService('GET /today/2026-11-02', Http::response(['pick' => self::pick('picked', '2026-11-03')]));
        $this->get('/today/2026-11-02')->assertStatus(503);
        foreach (['2026-02-30', '2026-1-01', 'today', '1999-13-01'] as $bad) {
            $this->get('/today/'.$bad)->assertNotFound();
        }
        $this->coreService('GET /today', Http::response(['pick' => ['state' => 'none', 'head' => ['leak']] + self::pick('none')]));
        Cache::flush();
        $this->get('/today')->assertStatus(503);
        $this->coreService('GET /today', Http::response(['pick' => ['paste' => self::pasteJson(['visibility' => 'unlisted'])] + self::pick()]));
        Cache::flush();
        $this->get('/today')->assertStatus(503);

        $this->coreService('GET /days', Http::response(['items' => [self::pick(), self::pick('none', '2026-11-07')], 'next' => null]));
        $this->get('/days')->assertOk();
    }

    public function test_random_and_next_never_cache_and_count_their_outcome(): void
    {
        $this->coreService('GET /discover/random', Http::response(['id' => 'Ab3dE5gH9jK1']));
        $found = $this->metric('doxland_web_discover_total', ['action' => 'random', 'result' => 'found']);
        $this->get('/random')->assertStatus(303)->assertRedirect('/p/Ab3dE5gH9jK1')->assertHeader('Cache-Control', 'no-store, private');
        $this->assertSame($found + 1, $this->metric('doxland_web_discover_total', ['action' => 'random', 'result' => 'found']));
        $this->coreService('GET /discover/random', Http::response(['error' => ['code' => 'not_found', 'message' => 'x']], 404));
        $this->get('/random')->assertStatus(303)->assertRedirect('/browse')->assertHeader('Cache-Control', 'no-store, private');
        $this->coreService('GET /pastes/Ab3dE5gH9jK1/next', Http::response(['id' => 'Ab3dE5gH9jK1']));
        $this->getJson('/p/Ab3dE5gH9jK1/next')->assertOk()->assertExactJson(['next' => null])->assertHeader('Cache-Control', 'no-store, private');
        $this->coreService('GET /pastes/Ab3dE5gH9jK1/next', Http::response(['id' => 'Zz3dE5gH9jK2']));
        $this->getJson('/p/Ab3dE5gH9jK1/next')->assertOk()->assertExactJson(['next' => '/p/Zz3dE5gH9jK2']);
        $this->get('/p/Ab3dE5gH9jK1/next')->assertStatus(303)->assertRedirect('/p/Zz3dE5gH9jK2');
    }

    public function test_name_styles_follow_the_rank_and_anyone_may_reset(): void
    {
        $user = $this->makeUser();
        $this->signIn($user);
        $this->useRank(null);
        $this->post('/account/style', ['colour' => 'ember', 'effect' => 'none'])->assertRedirect('/account')->assertSessionHasErrors('style');
        $this->assertSame([], $this->serviceRequests('core', 'PUT /account/style'));
        $this->coreService('PUT /account/style', Http::response(['colour' => null, 'effect' => 'none']));
        $this->post('/account/style', ['colour' => 'default', 'effect' => ''])->assertRedirect('/account')->assertSessionHas('notice.type', 'ok');
        $this->assertSame(['colour' => null, 'effect' => 'none'], $this->serviceRequests('core', 'PUT /account/style')[0]->data());

        $this->useRank('rich');
        $this->withSession([Ranks::SESSION_KEY => null]);
        $this->post('/account/style', ['colour' => 'lemon', 'effect' => 'none'])->assertSessionHasErrors('style');
        $this->post('/account/style', ['colour' => 'ember', 'effect' => 'sparkle'])->assertSessionHasErrors('style');
        $this->post('/account/style', ['colour' => ['ember'], 'effect' => 'glow'])->assertStatus(400);
        $this->post('/account/style', ['colour' => 'ember', 'effect' => 'glow'])->assertSessionHas('notice.type', 'ok');
        $this->assertSame(['colour' => 'ember', 'effect' => 'glow'], $this->serviceRequests('core', 'PUT /account/style')[1]->data());
        $this->useRank('elite');
        $this->withSession([Ranks::SESSION_KEY => null]);
        $this->post('/account/style', ['colour' => 'nebula', 'effect' => 'glitch'])->assertSessionHas('notice.type', 'ok');
        $this->coreService('PUT /account/style', Http::response(['error' => ['code' => 'style_not_allowed', 'message' => 'x']], 403));
        $this->post('/account/style', ['colour' => 'frost', 'effect' => 'shimmer'])->assertSessionHasErrors('style');
    }

    public function test_the_preferences_form_saves_the_name_style_it_carries(): void
    {
        $user = $this->makeUser();
        $this->signIn($user);
        $this->useRank('elite');
        $this->coreService('PUT /account/style', Http::response(['colour' => 'nebula', 'effect' => 'glow']));
        $this->post('/account/profile', ['locale' => 'en', 'theme' => 'classic', 'shortcuts' => '1', 'colour' => 'nebula', 'effect' => 'glow'])->assertRedirect('/account')->assertSessionHas('notice.type', 'ok');
        $this->assertSame(['colour' => 'nebula', 'effect' => 'glow'], $this->serviceRequests('core', 'PUT /account/style')[0]->data());
        $this->post('/account/profile', ['locale' => 'en', 'theme' => 'classic', 'shortcuts' => '1'])->assertRedirect('/account');
        $this->assertCount(1, $this->serviceRequests('core', 'PUT /account/style'));
        $this->useRank(null);
        $this->withSession([Ranks::SESSION_KEY => null]);
        $this->post('/account/profile', ['locale' => 'en', 'theme' => 'classic', 'colour' => 'nebula', 'effect' => 'glitch'])->assertRedirect('/account')->assertSessionHasErrors('style');
        $this->assertCount(1, $this->serviceRequests('core', 'PUT /account/style'));
    }

    public function test_the_stored_style_reads_the_object_core_answers(): void
    {
        $user = $this->makeUser();
        $this->signIn($user);
        $this->coreService('GET /account/style', Http::response(['colour' => 'nebula', 'effect' => 'glow', 'shown' => ['colour' => 'nebula', 'effect' => 'glow'], 'colours' => ['ember', 'nebula'], 'effects' => ['none', 'glow'], 'locked' => false]));
        $stored = app(StylesApi::class)->stored(Actor::user($user->id, 'user', $user->username, '127.0.0.1'));
        $this->assertSame(['colour' => 'nebula', 'effect' => 'glow'], $stored);
        $this->coreService('GET /account/style', Http::response(['colour' => null, 'effect' => 'none', 'shown' => null, 'colours' => ['made_up'], 'effects' => ['none'], 'locked' => true]));
        $this->expectException(CoreUnavailable::class);
        app(StylesApi::class)->stored(Actor::user($user->id, 'user', $user->username, '127.0.0.1'));
    }
}
