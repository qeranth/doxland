<?php

declare(strict_types=1);

namespace Tests\Feature\Community;

use App\Http\Controllers\Public\ContestController;
use App\Models\User;
use App\Support\Prefs\Shortcuts;
use App\Support\Prefs\Themes;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class PrefsAndContestTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private const WEEK = '2026-w45';

    public function test_guests_may_pick_a_free_theme_only(): void
    {
        $this->post('/prefs/theme', ['theme' => 'green', 'return_to' => '/browse'])
            ->assertStatus(303)->assertRedirect('/browse')->assertCookie(Themes::cookieName(false), 'green', false);
        $this->post('/prefs/theme', ['theme' => 'amber', 'return_to' => '/browse'])->assertRedirect('/browse')->assertCookieMissing(Themes::cookieName(false));
        $this->post('/prefs/theme', ['theme' => 'neon'])->assertRedirect('/')->assertCookieMissing(Themes::cookieName(false));
        $this->post('/prefs/theme', ['theme' => 'green', 'return_to' => '//evil.example/x'])->assertRedirect('/');
        $this->postJson('/prefs/theme', ['theme' => 'amber'])->assertOk()->assertExactJson(['theme' => 'classic', 'applied' => false, 'themes' => Themes::FREE]);
        $this->postJson('/prefs/theme', ['theme' => 'green'])->assertOk()->assertJsonPath('applied', true)->assertJsonPath('theme', 'green');
    }

    public function test_paid_ranks_unlock_every_theme_and_the_choice_is_stored(): void
    {
        $user = $this->makeUser();
        $this->signIn($user);
        $this->postJson('/prefs/theme', ['theme' => 'ice'])->assertOk()->assertJsonPath('applied', false);
        $this->assertSame('classic', User::query()->findOrFail($user->id)->theme);

        $this->flushSession();
        $this->useRank('elite');
        $this->signIn($user);
        $this->postJson('/prefs/theme', ['theme' => 'ice'])->assertOk()->assertExactJson(['theme' => 'ice', 'applied' => true, 'themes' => Themes::ALL])
            ->assertCookie(Themes::cookieName(false), 'ice', false);
        $this->assertSame('ice', User::query()->findOrFail($user->id)->theme);
    }

    public function test_shortcuts_switch_and_follow_the_account(): void
    {
        $this->postJson('/prefs/keys', ['keys' => '0'])->assertOk()->assertExactJson(['shortcuts' => false, 'applied' => true])->assertCookie(Shortcuts::cookieName(false), '0', false);
        $this->postJson('/prefs/keys', ['keys' => 'off'])->assertOk()->assertExactJson(['shortcuts' => true, 'applied' => false])->assertCookieMissing(Shortcuts::cookieName(false));

        $user = $this->makeUser();
        $this->signIn($user);
        $this->post('/prefs/keys', ['keys' => '0', 'return_to' => '/keyboard'])->assertRedirect('/keyboard');
        $this->assertFalse(User::query()->findOrFail($user->id)->shortcuts);
    }

    public function test_preference_changes_are_rate_limited_per_connection(): void
    {
        for ($i = 0; $i < 30; $i++) {
            $this->post('/prefs/keys', ['keys' => '1'])->assertStatus(303);
        }
        $this->post('/prefs/theme', ['theme' => 'green'])->assertStatus(429)->assertHeader('Retry-After');
    }

    public function test_entering_with_a_new_paste_carries_the_theme_to_the_form(): void
    {
        $this->signIn($this->makeUser());
        $this->coreService('GET /contests/'.self::WEEK, Http::response(self::contest()));
        $this->post('/contest/'.self::WEEK.'/enter', ['new' => '1'])->assertStatus(303)->assertRedirect('/new')
            ->assertSessionHas(ContestController::ENTRY, ['week' => self::WEEK, 'theme' => 'lighthouse']);

        $this->coreService('GET /contests/'.self::WEEK, Http::response(self::contest(['state' => 'voting'])));
        $this->post('/contest/'.self::WEEK.'/enter', ['new' => '1'])->assertRedirect('/contest/'.self::WEEK)->assertSessionHas('notice.type', 'error');
        $this->get('/contest/'.self::WEEK.'/enter')->assertRedirect('/contest/'.self::WEEK);
        $this->get('/contest/2026-w99/enter')->assertNotFound();
    }

    public function test_entering_an_existing_paste_is_validated_and_forwarded(): void
    {
        $this->signIn($this->makeUser());
        $this->post('/contest/'.self::WEEK.'/enter', ['paste_id' => '../../x'])->assertRedirect('/contest/'.self::WEEK.'/enter')->assertSessionHasErrors('paste_id');
        $this->assertSame([], $this->serviceRequests('core', 'POST /contests/'.self::WEEK.'/entries'));

        $this->coreService('POST /contests/'.self::WEEK.'/entries', Http::response(['error' => ['code' => 'not_eligible', 'message' => 'x', 'reason' => 'activity']], 403));
        $this->post('/contest/'.self::WEEK.'/enter', ['paste_id' => 'Ab3dE5gH9jK1'])->assertRedirect('/contest/'.self::WEEK.'/enter')->assertSessionHasErrors('paste_id');

        $this->coreService('POST /contests/'.self::WEEK.'/entries', Http::response(['entered' => true], 201));
        $this->post('/contest/'.self::WEEK.'/enter', ['paste_id' => 'Ab3dE5gH9jK1'])->assertRedirect('/contest/'.self::WEEK)->assertSessionHas('notice.type', 'ok');
        $requests = $this->serviceRequests('core', 'POST /contests/'.self::WEEK.'/entries');
        $this->assertSame(['paste_id' => 'Ab3dE5gH9jK1'], $requests[1]->data());

        $this->post('/contest/'.self::WEEK.'/withdraw')->assertRedirect('/contest/'.self::WEEK)->assertSessionHas('notice.type', 'error');
        $this->assertSame([], $this->serviceRequests('core', 'POST /contests/'.self::WEEK.'/entries/withdraw'));
        $this->coreService('POST /contests/'.self::WEEK.'/entries/withdraw', Http::response(['withdrawn' => true]));
        $this->post('/contest/'.self::WEEK.'/withdraw', ['confirm' => '1'])->assertRedirect('/contest/'.self::WEEK)->assertSessionHas('notice.type', 'ok');
    }

    public function test_votes_are_validated_and_the_answer_must_match(): void
    {
        $this->signIn($this->makeUser());
        $this->postJson('/contest/'.self::WEEK.'/vote', ['entry' => 'x'])->assertStatus(422);
        $this->postJson('/contest/'.self::WEEK.'/vote', [])->assertStatus(422);
        $this->assertSame([], $this->serviceRequests('core', 'POST /contests/'.self::WEEK.'/votes'));

        $this->coreService('POST /contests/'.self::WEEK.'/votes', Http::response(['vote' => 'Ab3dE5gH9jK1', 'state' => 'held']));
        $this->postJson('/contest/'.self::WEEK.'/vote', ['entry' => 'Ab3dE5gH9jK1'])->assertOk()->assertExactJson(['vote' => 'Ab3dE5gH9jK1', 'recorded' => true]);
        $this->postJson('/contest/'.self::WEEK.'/vote', ['entry' => 'none'])->assertStatus(503);
        $requests = $this->serviceRequests('core', 'POST /contests/'.self::WEEK.'/votes');
        $this->assertSame(['paste_id' => 'Ab3dE5gH9jK1'], $requests[0]->data());
        $this->assertSame(['paste_id' => null], $requests[1]->data());

        $this->coreService('POST /contests/'.self::WEEK.'/votes', Http::response(['error' => ['code' => 'not_eligible', 'message' => 'x', 'reason' => 'age']], 403));
        $this->post('/contest/'.self::WEEK.'/vote', ['entry' => 'Ab3dE5gH9jK1'])->assertRedirect('/contest/'.self::WEEK)
            ->assertSessionHas('notice', ['type' => 'error', 'text' => $this->t('community.contest.cannot_vote.age')]);
        $this->postJson('/contest/'.self::WEEK.'/vote', ['entry' => 'Ab3dE5gH9jK1'])->assertForbidden()->assertJsonPath('error.reason', 'age')->assertJsonPath('error.code', 'not_eligible');
    }

    public function test_contest_pages_keep_one_ordering_seed_per_session(): void
    {
        $this->signIn($this->makeUser());
        $this->coreService('GET /contests/current', Http::response(self::contest()));
        $this->get('/contest')->assertOk();
        $this->get('/contest')->assertOk();
        $requests = $this->serviceRequests('core', 'GET /contests/current');
        $this->assertCount(2, $requests);
        $this->assertMatchesRegularExpression('/[?&]seed=[A-Za-z0-9_-]{16,}/', $requests[0]->url());
        $this->assertSame(parse_url($requests[0]->url(), PHP_URL_QUERY), parse_url($requests[1]->url(), PHP_URL_QUERY));
        $this->get('/contest/2026-45')->assertNotFound();
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function contest(array $overrides = []): array
    {
        return $overrides + [
            'week' => self::WEEK, 'theme' => 'lighthouse', 'state' => 'entry',
            'opens_at' => '2026-11-02T00:00:00Z', 'entry_closes_at' => '2026-11-05T00:00:00Z', 'voting_closes_at' => '2026-11-08T00:00:00Z', 'final_at' => '2026-11-09T00:00:00Z',
            'entries' => [], 'mine' => ['entry' => null, 'vote' => null, 'can_enter' => true, 'can_vote' => false, 'reason' => null], 'accepted' => 0,
        ];
    }
}
