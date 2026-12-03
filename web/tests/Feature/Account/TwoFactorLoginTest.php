<?php

declare(strict_types=1);

namespace Tests\Feature\Account;

use App\Auth\Authenticator;
use App\Auth\RecoveryCodes;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class TwoFactorLoginTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1])]);
    }

    public function test_password_step_leads_to_the_code_step_without_signing_in(): void
    {
        $user = $this->makeUser();
        $this->enableTotp($user);
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])->assertStatus(303)->assertRedirect('/login/2fa');
        $this->assertGuest();
        $this->get('/login/2fa')->assertOk()->assertSee('autocomplete="one-time-code"', false);
        $this->forgetSessionCookie();
        $this->get('/login/2fa')->assertStatus(303)->assertRedirect('/login');
    }

    public function test_a_valid_code_signs_in_and_marks_the_second_factor(): void
    {
        $user = $this->makeUser();
        $secret = $this->enableTotp($user);
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()]);
        $before = $this->currentSessionId();
        $this->post('/login/2fa', ['code' => $this->totpCode($secret)])->assertStatus(303)->assertRedirect('/account');
        $this->assertAuthenticatedAs($user);
        $this->assertNotSame($before, $this->currentSessionId());
        $this->assertIsInt(session(Authenticator::SECOND_FACTOR_AT));
        $this->assertSame(['totp_required', 'totp_success'], $this->outcomes());
    }

    public function test_a_used_code_cannot_be_replayed(): void
    {
        $user = $this->makeUser();
        $secret = $this->enableTotp($user);
        $code = $this->totpCode($secret);
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()]);
        $this->post('/login/2fa', ['code' => $code])->assertRedirect('/account');
        $this->post('/logout');

        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()]);
        $this->post('/login/2fa', ['code' => $code])->assertRedirect('/login/2fa');
        $this->assertGuest();
        $this->assertSame($this->t('account.login.code_invalid'), $this->errorFor('code'));

        $previous = $this->totpCode($secret, -1);
        $this->post('/login/2fa', ['code' => $previous])->assertRedirect('/login/2fa');
        $this->assertGuest();
    }

    public function test_five_wrong_codes_discard_the_pending_login(): void
    {
        $user = $this->makeUser();
        $secret = $this->enableTotp($user);
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()]);
        $good = $this->totpCode($secret);
        $wrong = $good === '000000' ? '111111' : '000000';
        for ($i = 0; $i < 4; $i++) {
            $this->post('/login/2fa', ['code' => $wrong])->assertRedirect('/login/2fa');
        }
        $this->post('/login/2fa', ['code' => $wrong])->assertRedirect('/login');
        $this->assertNull(session(Authenticator::PENDING));
        $this->post('/login/2fa', ['code' => $good])->assertRedirect('/login');
        $this->assertGuest();

        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()]);
        $this->post('/login/2fa', ['code' => $good])->assertRedirect('/login');
        $this->assertGuest();
    }

    public function test_the_pending_login_expires_after_five_minutes(): void
    {
        $user = $this->makeUser();
        $secret = $this->enableTotp($user);
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()]);
        $this->travel(301)->seconds();
        $this->post('/login/2fa', ['code' => $this->totpCode($secret)])->assertRedirect('/login');
        $this->assertGuest();
        $this->get('/login/2fa')->assertRedirect('/login');
    }

    public function test_the_code_step_needs_a_pending_login(): void
    {
        $this->get('/login/2fa')->assertStatus(303)->assertRedirect('/login');
        $this->post('/login/2fa', ['code' => '123456'])->assertRedirect('/login');
        $this->withGuestSession([Authenticator::PENDING => ['user_id' => 'not-a-uuid', 'at' => 'x']])->get('/login/2fa')->assertRedirect('/login');
    }

    public function test_a_recovery_code_works_exactly_once(): void
    {
        $user = $this->makeUser();
        $this->enableTotp($user);
        $code = 'abcd-efgh-2345';
        DB::insert("INSERT INTO user_recovery_codes (user_id, code_hash) VALUES (?, decode(?, 'hex'))", [$user->id, RecoveryCodes::hashHex('abcdefgh2345')]);

        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()]);
        $this->post('/login/2fa', ['code' => mb_strtoupper($code)])->assertRedirect('/account');
        $this->assertAuthenticatedAs($user);
        $this->post('/logout');

        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()]);
        $this->post('/login/2fa', ['code' => $code])->assertRedirect('/login/2fa');
        $this->assertGuest();
        $this->assertTrue($this->dbValue('SELECT used_at IS NOT NULL FROM user_recovery_codes WHERE user_id = ?', [$user->id]));
    }

    public function test_another_users_recovery_code_is_useless(): void
    {
        $user = $this->makeUser();
        $other = $this->makeUser('bob_02');
        $this->enableTotp($user);
        $this->enableTotp($other);
        DB::insert("INSERT INTO user_recovery_codes (user_id, code_hash) VALUES (?, decode(?, 'hex'))", [$other->id, RecoveryCodes::hashHex('abcdefgh2345')]);
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()]);
        $this->post('/login/2fa', ['code' => 'abcd-efgh-2345'])->assertRedirect('/login/2fa');
        $this->assertGuest();
    }

    /** @return list<string> */
    private function outcomes(): array
    {
        return $this->dbColumn('SELECT outcome FROM login_attempts ORDER BY id');
    }
}
