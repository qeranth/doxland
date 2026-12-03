<?php

declare(strict_types=1);

namespace Tests\Feature\Account;

use App\Auth\Authenticator;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class ReauthTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1])]);
    }

    public function test_stale_password_redirects_to_reauth_and_back(): void
    {
        $this->signIn($this->makeUser(), true, false);
        $this->get('/account/password')->assertStatus(303)->assertRedirect('/account/reauth');
        $this->get('/account/reauth')->assertOk()->assertSee('href="/account/password"', false);
        $before = $this->currentSessionId();
        $this->post('/account/reauth', ['password_proof' => self::proof()])->assertStatus(303)->assertRedirect('/account/password');
        $this->assertNotSame($before, $this->currentSessionId());
        $this->get('/account/password')->assertOk();
    }

    public function test_reauth_expires_after_fifteen_minutes(): void
    {
        $this->signIn($this->makeUser());
        $this->get('/account/password')->assertOk();
        $this->travel(16)->minutes();
        $this->get('/account/password')->assertRedirect('/account/reauth');
    }

    public function test_wrong_password_is_refused_and_throttled(): void
    {
        $this->signIn($this->makeUser(), true, false);
        for ($i = 0; $i < 5; $i++) {
            $this->post('/account/reauth', ['password_proof' => self::proof('wrong-'.$i)])->assertRedirect('/account/reauth');
        }
        $this->assertSame($this->t('account.reauth.invalid'), $this->errorFor('password'));
        $this->post('/account/reauth', ['password_proof' => self::proof()])->assertRedirect('/account/reauth');
        $this->assertSame($this->t('account.reauth.throttled', ['minutes' => 15]), $this->errorFor('password'));
        $this->assertNull(session(Authenticator::REAUTH_AT));
    }

    public function test_a_legacy_account_is_told_to_sign_in_with_its_password_and_a_raw_password_is_ignored(): void
    {
        $this->signIn($this->makeLegacyUser(), true, false);
        $this->post('/account/reauth', ['password_proof' => self::proof()])->assertRedirect('/account/reauth');
        $this->assertSame($this->t('account.errors.legacy_sign_in_required'), $this->errorFor('password'));
        $this->assertNull(session(Authenticator::REAUTH_AT));
    }

    public function test_a_raw_password_never_reauthenticates(): void
    {
        $this->signIn($this->makeUser(), true, false);
        $this->post('/account/reauth', ['password' => self::PASSWORD])->assertRedirect('/account/reauth');
        $this->assertNull(session(Authenticator::REAUTH_AT));
    }

    public function test_the_intended_path_cannot_point_outside(): void
    {
        $this->signIn($this->makeUser(), true, false);
        $this->withSession([Authenticator::INTENDED => 'https://evil.example/'])->post('/account/reauth', ['password_proof' => self::proof()])->assertRedirect('/account');
    }

    public function test_a_post_remembers_the_page_it_came_from(): void
    {
        $this->signIn($this->makeUser(), true, false);
        $this->from(url('/account/sessions'))->post('/account/sessions/revoke-others')->assertRedirect('/account/reauth');
        $this->assertSame('/account/sessions', session(Authenticator::INTENDED));
    }
}
