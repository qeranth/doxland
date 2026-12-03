<?php

declare(strict_types=1);

namespace Tests\Feature\Account;

use App\Auth\Authenticator;
use App\Auth\Base32;
use App\Auth\Totp;
use App\Http\Controllers\Account\TwoFactorController;
use App\Seal\Purpose;
use App\Seal\Seals;
use Carbon\CarbonImmutable;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class TwoFactorSetupTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1])]);
    }

    public function test_full_enrolment_flow(): void
    {
        $user = $this->makeUser();
        $other = $this->registerSession($user);
        $current = $this->signIn($user, false);
        $this->get('/account/2fa')->assertOk()->assertSee($this->t('account.two_factor.state.off'));

        $this->post('/account/2fa/enable')->assertStatus(303)->assertRedirect('/account/2fa');
        $this->assertFalse($this->dbValue('SELECT confirmed_at IS NOT NULL FROM user_totp WHERE user_id = ?', [$user->id]));
        $stored = (string) $this->dbValue("SELECT encode(secret_sealed, 'hex') FROM user_totp WHERE user_id = ?", [$user->id]);
        $this->assertNull($this->dbValue('SELECT secret_encrypted FROM user_totp WHERE user_id = ?', [$user->id]));
        $secret = $this->pendingSecret($user->id);
        $this->assertMatchesRegularExpression('/\A[A-Z2-7]{32}\z/', $secret);
        $this->assertStringStartsWith(bin2hex("DXS1\x01\x20\x01"), $stored);
        $this->assertStringNotContainsString(bin2hex($secret), $stored);

        $this->get('/account/2fa')->assertOk()->assertSee(implode(' ', mb_str_split($secret, 4)))->assertSee('/account/2fa/qr.svg', false);
        $qr = $this->get('/account/2fa/qr.svg')->assertOk();
        $this->assertSame('image/svg+xml', $qr->headers->get('Content-Type'));
        $this->assertStringContainsString('no-store', (string) $qr->headers->get('Cache-Control'));
        $this->assertStringContainsString('<svg', (string) $qr->getContent());

        $code = Totp::code((string) Base32::decode($secret), Totp::step(CarbonImmutable::now()->getTimestamp()));
        $this->post('/account/2fa/confirm', ['code' => $code === '000000' ? '111111' : '000000'])->assertRedirect('/account/2fa');
        $this->assertSame($this->t('account.two_factor.code_invalid'), $this->errorFor('code'));

        $this->post('/account/2fa/confirm', ['code' => mb_substr($code, 0, 3).' '.mb_substr($code, 3)])->assertRedirect('/account/2fa');
        $codes = $this->flashedCodes();
        $this->assertCount(10, $codes);
        $this->assertTrue($this->dbValue('SELECT confirmed_at IS NOT NULL FROM user_totp WHERE user_id = ?', [$user->id]));
        $this->assertSame(10, DB::table('user_recovery_codes')->where('user_id', $user->id)->whereNull('used_at')->count());
        $this->assertIsInt(session(Authenticator::SECOND_FACTOR_AT));
        $this->assertSame('revoked', $this->sessionState($other['id']));
        $this->assertSame('active', $this->sessionState($current));

        $page = $this->get('/account/2fa')->assertOk();
        foreach ($codes as $shown) {
            $page->assertSee($shown);
        }
        $this->get('/account/2fa')->assertOk()->assertDontSee($codes[0]);
        $this->get('/account/2fa/qr.svg')->assertNotFound();
        $this->post('/account/2fa/enable')->assertRedirect('/account/2fa');
        $this->assertSame($this->t('account.two_factor.already_on'), $this->errorFor('code'));
    }

    public function test_the_pending_key_is_hidden_without_a_recent_password(): void
    {
        $user = $this->makeUser();
        $this->signIn($user, false);
        $this->post('/account/2fa/enable');
        $secret = $this->pendingSecret($user->id);
        $this->travel(16)->minutes();
        $this->get('/account/2fa')->assertOk()->assertDontSee(implode(' ', mb_str_split($secret, 4)))->assertDontSee('qr.svg');
        $this->get('/account/2fa/qr.svg')->assertRedirect('/account/reauth');
    }

    public function test_enrolment_needs_a_recent_password(): void
    {
        $user = $this->makeUser();
        $this->signIn($user, false, false);
        $this->post('/account/2fa/enable')->assertRedirect('/account/reauth');
        $this->assertSame(0, DB::table('user_totp')->count());
    }

    public function test_disabling_needs_a_valid_code(): void
    {
        $user = $this->makeUser();
        $secret = $this->enableTotp($user);
        $this->signIn($user);
        $this->post('/account/2fa/disable', ['code' => '12345'])->assertRedirect('/account/2fa');
        $this->assertSame(1, DB::table('user_totp')->count());
        $this->post('/account/2fa/disable', ['code' => $this->totpCode($secret)])->assertRedirect('/account/2fa');
        $this->assertSame(0, DB::table('user_totp')->count());
        $this->assertNull(session(Authenticator::SECOND_FACTOR_AT));
    }

    public function test_staff_cannot_disable_two_factor(): void
    {
        $user = $this->staff();
        $secret = $this->pendingSecret($user->id);
        $this->signIn($user);
        $this->post('/account/2fa/disable', ['code' => $this->totpCode($secret)])->assertRedirect('/account/2fa');
        $this->assertSame($this->t('account.two_factor.staff_cannot_disable'), $this->errorFor('code'));
        $this->assertSame(1, DB::table('user_totp')->count());
    }

    public function test_regenerating_recovery_codes_invalidates_the_old_ones(): void
    {
        $user = $this->makeUser();
        $secret = $this->enableTotp($user);
        $this->signIn($user);
        $this->post('/account/2fa/recovery-codes', ['code' => $this->totpCode($secret)])->assertRedirect('/account/2fa');
        $first = $this->flashedCodes();
        $this->get('/account/2fa');
        $this->post('/account/2fa/recovery-codes', ['code' => $first[1] ?? ''])->assertRedirect('/account/2fa');
        $second = $this->flashedCodes();
        $this->assertCount(10, $second);
        $this->assertSame([], array_intersect($first, $second));
        $this->assertSame(10, DB::table('user_recovery_codes')->where('user_id', $user->id)->count());

        $this->post('/logout');
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()]);
        $this->post('/login/2fa', ['code' => $first[0]])->assertRedirect('/login/2fa');
        $this->post('/login/2fa', ['code' => $second[0]])->assertRedirect('/account');
    }

    /** @return list<string> */
    private function flashedCodes(): array
    {
        $codes = session(TwoFactorController::CODES_FLASH);

        return is_array($codes) ? array_values(array_filter($codes, is_string(...))) : [];
    }

    public function test_recovery_codes_need_two_factor_on(): void
    {
        $this->signIn($this->makeUser());
        $this->post('/account/2fa/recovery-codes')->assertRedirect('/account/2fa');
        $this->assertSame(0, DB::table('user_recovery_codes')->count());
    }

    public function test_a_tampered_secret_fails_closed(): void
    {
        $user = $this->makeUser();
        $this->enableTotp($user);
        DB::update("UPDATE user_totp SET secret_sealed = decode(?, 'hex') WHERE user_id = ?", [bin2hex(app(Seals::class)->seal(Purpose::TotpSecret, $user->id, $user->id, 99, 'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA')), $user->id]);
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()]);
        $this->post('/login/2fa', ['code' => '123456'])->assertRedirect('/login/2fa');
        $this->assertGuest();
    }

    private function pendingSecret(string $userId): string
    {
        $version = $this->dbValue('SELECT secret_v FROM user_totp WHERE user_id = ?', [$userId]);
        $sealed = (string) hex2bin((string) $this->dbValue("SELECT encode(secret_sealed, 'hex') FROM user_totp WHERE user_id = ?", [$userId]));
        $this->assertIsInt($version);

        return app(Seals::class)->open(Purpose::TotpSecret, $userId, $userId, $version, $sealed);
    }
}
