<?php

declare(strict_types=1);

namespace Tests\Feature\Account;

use App\Auth\RegisteredSession;
use App\Models\User;
use Carbon\CarbonImmutable;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class SessionTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1])]);
    }

    public function test_account_pages_need_a_login(): void
    {
        foreach (['/account', '/account/sessions', '/account/2fa', '/account/api-keys', '/account/pastes', '/account/password', '/account/delete'] as $path) {
            $this->get($path)->assertRedirect('/login/back'.$path);
        }
        $this->post('/account/password', [])->assertRedirect('/login');
    }

    public function test_a_revoked_registry_row_signs_the_user_out(): void
    {
        $user = $this->makeUser();
        $id = $this->signIn($user);
        $this->get('/account')->assertOk();
        DB::update('UPDATE user_sessions SET revoked_at = now() WHERE id = ?', [$id]);
        $this->get('/account')->assertStatus(303)->assertRedirect('/login');
        $this->assertGuest();
    }

    public function test_a_session_without_a_registry_key_is_refused(): void
    {
        $this->actingAs($this->makeUser());
        $this->get('/account')->assertRedirect('/login');
        $this->assertGuest();
    }

    public function test_the_absolute_lifetime_is_twelve_hours(): void
    {
        $user = $this->makeUser();
        $id = $this->signIn($user, true, true, CarbonImmutable::now()->subHours(12)->subSecond());
        $this->get('/account')->assertRedirect('/login');
        $this->assertGuest();
        $this->assertSame('revoked', $this->sessionState($id));
    }

    public function test_last_seen_is_refreshed_at_most_once_a_minute(): void
    {
        $user = $this->makeUser();
        $id = $this->signIn($user, true, true, CarbonImmutable::now()->subMinutes(5));
        $this->get('/account')->assertOk();
        $first = $this->dbValue('SELECT last_seen_at::text FROM user_sessions WHERE id = ?', [$id]);
        $this->get('/account')->assertOk();
        $second = $this->dbValue('SELECT last_seen_at::text FROM user_sessions WHERE id = ?', [$id]);
        $this->assertIsString($first);
        $this->assertSame($first, $second);
        $this->assertGreaterThan(CarbonImmutable::now()->subMinute(), CarbonImmutable::parse($first));
    }

    public function test_banning_signs_out_existing_sessions(): void
    {
        $admin = $this->makeUser('root_admin', 'admin');
        $user = $this->makeUser();
        $this->signIn($user);
        User::query()->whereKey($user->id)->update(['banned_at' => CarbonImmutable::now(), 'banned_by' => $admin->id, 'ban_reason' => 'spam']);
        $this->actingAs($user->refresh());
        $this->get('/account')->assertRedirect('/login');
        $this->assertGuest();
    }

    public function test_the_list_shows_only_own_sessions_with_a_current_marker(): void
    {
        $user = $this->makeUser();
        $other = $this->makeUser('bob_02');
        $this->registerSession($other);
        $this->registerSession($user);
        $this->signIn($user);
        $response = $this->get('/account/sessions')->assertOk();
        $sessions = $response->viewData('sessions');
        $this->assertIsArray($sessions);
        $this->assertCount(2, $sessions);
        $ids = [];
        foreach ($sessions as $session) {
            $this->assertInstanceOf(RegisteredSession::class, $session);
            $ids[] = $session->id;
        }
        $this->assertContains($response->viewData('currentId'), $ids);
    }

    public function test_another_users_session_cannot_be_revoked(): void
    {
        $user = $this->makeUser();
        $other = $this->makeUser('bob_02');
        $foreign = $this->registerSession($other);
        $this->signIn($user);
        $this->post('/account/sessions/'.$foreign['id'].'/revoke')->assertRedirect('/account/sessions');
        $this->assertSame($this->t('account.sessions.not_found'), $this->errorFor('session'));
        $this->assertSame('active', $this->sessionState($foreign['id']));
    }

    public function test_own_sessions_can_be_revoked_one_by_one_or_all_others(): void
    {
        $user = $this->makeUser();
        $a = $this->registerSession($user);
        $b = $this->registerSession($user);
        $c = $this->registerSession($user);
        $current = $this->signIn($user);
        $this->post('/account/sessions/'.$a['id'].'/revoke')->assertRedirect('/account/sessions');
        $this->assertSame('revoked', $this->sessionState($a['id']));
        $this->assertSame('active', $this->sessionState($b['id']));

        $this->post('/account/sessions/revoke-others')->assertRedirect('/account/sessions');
        $this->assertSame('revoked', $this->sessionState($b['id']));
        $this->assertSame('revoked', $this->sessionState($c['id']));
        $this->assertSame('active', $this->sessionState($current));
        $this->assertAuthenticatedAs($user);
    }

    public function test_sign_out_everywhere_includes_this_session(): void
    {
        $user = $this->makeUser();
        $other = $this->registerSession($user);
        $current = $this->signIn($user);
        $this->post('/account/sessions/revoke-all')->assertStatus(303)->assertRedirect('/login');
        $this->assertGuest();
        $this->assertSame('revoked', $this->sessionState($other['id']));
        $this->assertSame('revoked', $this->sessionState($current));
    }

    public function test_revoking_needs_a_recent_password(): void
    {
        $user = $this->makeUser();
        $other = $this->registerSession($user);
        $this->signIn($user, true, false);
        $this->from('/account/sessions')->post('/account/sessions/'.$other['id'].'/revoke')->assertStatus(303)->assertRedirect('/account/reauth');
        $this->assertSame('active', $this->sessionState($other['id']));
    }
}
