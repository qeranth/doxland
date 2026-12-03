<?php

declare(strict_types=1);

namespace Tests\Feature\Account;

use App\Auth\AccountKeys;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class PasswordChangeTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private const NEW_PASSWORD = 'a-brand-new-secret-9';

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1])]);
    }

    public function test_the_form_hands_the_keyring_wrap_to_the_owner_and_starts_the_crypto_worker(): void
    {
        $this->signIn($this->makeUser());
        $response = $this->get('/account/password')->assertOk();
        $this->assertSame(self::vaultWrap(), $response->viewData('vaultWrap'));
        $this->assertFalse($response->viewData('legacyAccount'));
        $this->assertStringContainsString("'wasm-unsafe-eval'", (string) $response->headers->get('Content-Security-Policy'));
    }

    public function test_change_stores_the_new_verifier_and_wrap_and_revokes_other_sessions(): void
    {
        $user = $this->makeUser();
        $other = $this->registerSession($user);
        $current = $this->signIn($user);
        $changedBefore = $user->password_changed_at;
        $this->travel(1)->seconds();
        $this->post('/account/password', $this->form())->assertStatus(303)->assertRedirect('/account');
        $user->refresh();
        $this->assertSame(2, $user->vault_v);
        $this->assertSame(self::vaultWrap(self::NEW_PASSWORD), app(AccountKeys::class)->wrapOf($user));
        $this->assertTrue($user->password_changed_at->greaterThan($changedBefore));
        $this->assertSame('revoked', $this->sessionState($other['id']));
        $this->assertSame('active', $this->sessionState($current));
        $this->get('/account')->assertOk();
        $this->post('/logout');
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof()])->assertRedirect('/login');
        $this->post('/login', ['username' => 'alice_01', 'password_proof' => self::proof(self::NEW_PASSWORD)])->assertRedirect('/account');
    }

    public function test_the_current_proof_new_proof_and_wrap_are_required_and_must_differ(): void
    {
        $user = $this->makeUser();
        $this->signIn($user);
        $this->post('/account/password', ['current_password_proof' => self::proof('wrong')] + $this->form())->assertRedirect('/account/password');
        $this->assertSame($this->t('account.reauth.invalid'), $this->errorFor('current_password'));
        $this->post('/account/password', ['new_password_proof' => self::proof()] + $this->form())->assertRedirect('/account/password');
        $this->assertSame($this->t('account.errors.password_unchanged'), $this->errorFor('password'));
        $this->post('/account/password', ['vault_wrap' => 'short'] + $this->form())->assertRedirect('/account/password');
        $this->post('/account/password', ['password' => self::NEW_PASSWORD, 'password_confirmation' => self::NEW_PASSWORD])->assertRedirect('/account/password');
        $this->assertSame(1, $user->refresh()->vault_v);
        $this->assertSame(self::vaultWrap(), app(AccountKeys::class)->wrapOf($user));
    }

    public function test_a_legacy_account_must_sign_in_with_its_password_first(): void
    {
        $user = $this->makeLegacyUser();
        $this->signIn($user);
        $this->assertTrue($this->get('/account/password')->assertOk()->viewData('legacyAccount'));
        $this->post('/account/password', $this->form())->assertRedirect('/account/password');
        $this->assertSame(1, $user->refresh()->auth_scheme);
    }

    public function test_five_changes_per_hour(): void
    {
        $this->signIn($this->makeUser());
        for ($i = 0; $i < 5; $i++) {
            $this->post('/account/password', ['current_password_proof' => self::proof('x')]);
        }
        $this->post('/account/password', $this->form())->assertRedirect('/account/password');
        $this->assertSame($this->t('account.password.throttled', ['minutes' => 60]), $this->errorFor('password'));
    }

    /** @return array<string, string> */
    private function form(): array
    {
        return [
            'current_password_proof' => self::proof(),
            'new_password_proof' => self::proof(self::NEW_PASSWORD),
            'vault_wrap' => self::vaultWrap(self::NEW_PASSWORD),
        ];
    }
}
