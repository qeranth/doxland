<?php

declare(strict_types=1);

namespace Tests\Feature\PanelView;

use App\Auth\TwoFactorState;
use App\Http\Controllers\Account\ApiKeyController;
use App\Http\Controllers\Account\TwoFactorController;
use App\Models\User;
use App\Support\I18n\Locales;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\ViewErrorBag;
use Tests\Feature\Account\Concerns\UsesAccounts;
use Tests\TestCase;

final class AccountPagesTest extends TestCase
{
    use RefreshDatabase;
    use UsesAccounts;

    private const KEY = 'doxland_AbCdEfGhIjKlMnOpQrStUvWxYz012345';

    protected function setUp(): void
    {
        parent::setUp();
        Http::fake([self::CORE.'/stats' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1])]);
    }

    public function test_login_puts_the_error_first_and_ties_it_to_both_fields(): void
    {
        $html = $this->page('/login');
        $this->assertStringContainsString('<div class="panel panel-narrow acct-auth">', $html);
        $this->assertMatchesRegularExpression('#<div class="fields">\s*<label for="username">username</label>\s*<div class="ctl"><input type="text" id="username" name="username"#', $html);
        $this->assertMatchesRegularExpression('#<input type="password" id="password" required maxlength="1024" autocomplete="current-password" data-account-password\s*>#', $html);
        $this->assertStringNotContainsString('aria-invalid', $html);

        $this->post('/login', ['username' => 'nobody_here', 'password' => 'wrong-password-123'])->assertRedirect('/login');
        $html = $this->page('/login');
        $error = mb_strpos($html, 'id="login-error"');
        $this->assertIsInt($error);
        $this->assertLessThan(mb_strpos($html, '<form method="post" action="http://127.0.0.1/login"'), $error);
        $this->assertSame(2, mb_substr_count($html, 'aria-invalid="true" aria-describedby="login-error"'));
    }

    public function test_register_keeps_the_proof_of_work_hooks_and_the_password_policy(): void
    {
        $challenge = 'v1.register.18.1793427200.AQIDBAUGBwgJCgsMDQ4PEA.AeTd0123456789abcdefghijklmnopqrstuvwxyzABC';
        Http::fake([self::CORE.'/pow/challenge' => Http::response(['challenge' => $challenge, 'bits' => 18, 'expires_at' => '2026-10-31T09:10:00Z'])]);
        $html = $this->page('/register');
        $this->assertStringContainsString('data-pow-scope="register"', $html);
        $this->assertStringContainsString('data-pow-challenge="'.$challenge.'"', $html);
        $this->assertStringContainsString('data-pow-status', $html);
        $this->assertStringContainsString('id="password" required minlength="10" maxlength="1024" autocomplete="new-password" data-account-password="new"', $html);
        $this->assertStringNotContainsString('name="password"', $html);
        $this->assertStringContainsString($this->t('account.register.password_hint'), $html);
        $this->assertStringContainsString('<div class="after acts">', $html);
    }

    public function test_the_profile_offers_every_registered_language_in_its_own_script(): void
    {
        $user = $this->makeUser();
        $this->signIn($user);
        $html = $this->page('/account');
        $languages = mb_substr($html, (int) mb_strpos($html, '<select id="locale"'), (int) mb_strpos($html, '</select>', (int) mb_strpos($html, '<select id="locale"')) - (int) mb_strpos($html, '<select id="locale"'));
        $this->assertSame(27, mb_substr_count($languages, '<option value="'));
        $this->assertMatchesRegularExpression('#<option value="ar" lang="ar" dir="rtl"\s*>العربية</option>#u', $html);
        $this->assertMatchesRegularExpression('#<option value="en" lang="en" dir="ltr"\s+selected>english</option>#', $html);
        $this->assertSame(1, mb_substr_count($languages, 'selected>'));
        $this->assertMatchesRegularExpression('#\s+aria-current="page"\s*><span class="bk" aria-hidden="true">\[&nbsp;</span>overview<span class="bk" aria-hidden="true">&nbsp;\]</span>#', $html);
        $this->assertStringContainsString('two-step sign-in: off', $html);
    }

    public function test_an_unknown_stored_language_preselects_the_page_language_instead_of_the_first_entry(): void
    {
        $user = $this->makeUser();
        $user->locale = 'xx';
        $this->app->setLocale('tr');
        $html = view('account.overview', [
            'user' => $user,
            'blocks' => ['pastes' => null, 'profile' => null, 'notifications' => null, 'security' => ['twoFactor' => TwoFactorState::Off, 'devices' => 1], 'telegram' => null, 'rank' => null],
            'prefs' => ['theme' => 'classic', 'themes' => ['classic', 'green'], 'shortcuts' => false],
            'locales' => $this->app->make(Locales::class)->all(),
            'errors' => new ViewErrorBag,
        ])->render();
        $this->assertMatchesRegularExpression('#<option value="tr" lang="tr" dir="ltr"\s+selected>#', $html);
        $this->assertSame(2, mb_substr_count($html, 'selected>'));
        $this->assertSame(5, mb_substr_count($html, e($this->t('account.common.unavailable'))));
    }

    public function test_two_factor_off_explains_the_steps(): void
    {
        $this->signIn($this->makeUser());
        $html = $this->page('/account/2fa');
        $this->assertSame(1, preg_match('#<ol class="steps">(.*?)</ol>#s', $html, $steps));
        $this->assertSame(3, mb_substr_count($steps[1] ?? '', '<li>'));
        $this->assertStringContainsString('action="http://127.0.0.1/account/2fa/enable"', $html);
        $this->assertStringNotContainsString('<img', $html);
    }

    public function test_two_factor_setup_lays_out_the_qr_code_the_key_and_the_code_field(): void
    {
        $user = $this->makeUser();
        $this->signIn($user);
        $this->post('/account/2fa/enable')->assertRedirect('/account/2fa');
        $html = $this->page('/account/2fa');
        $this->assertStringContainsString('<div class="totp">', $html);
        $this->assertStringContainsString('<img class="qr" src="http://127.0.0.1/account/2fa/qr.svg" width="240" height="240"', $html);
        preg_match('#id="totp-key" dir="ltr" aria-labelledby="totp-key-label">((?:[A-Z2-7]{4} ?)+)</code>#', $html, $key);
        $secret = str_replace(' ', '', $key[1] ?? '');
        $this->assertNotSame('', $secret);
        $this->assertStringContainsString('<span class="copy-source" id="totp-secret" hidden>'.$secret.'</span>', $html);
        $this->assertStringContainsString('data-copy="#totp-secret" hidden', $html);
        $this->assertStringContainsString('id="code" name="code" required inputmode="numeric" pattern="[0-9 ]{6,7}" maxlength="7" autocomplete="one-time-code"', $html);
        $this->assertStringContainsString('data-confirm="'.e($this->t('account.two_factor.cancel_setup_confirm')).'"', $html);
    }

    public function test_new_recovery_codes_are_a_numbered_left_to_right_list(): void
    {
        $user = $this->makeUser();
        $this->enableTotp($user);
        $codes = [];
        for ($i = 0; $i < 10; $i++) {
            $codes[] = sprintf('%04x-%04x-%04x', $i, $i + 1, $i + 2);
        }
        $this->signIn($user);
        $this->withSession([TwoFactorController::CODES_FLASH => $codes]);
        $html = $this->page('/account/2fa');
        $this->assertStringContainsString('<fieldset class="zone zone-ok">', $html);
        $this->assertStringContainsString('<ol class="codes" id="recovery-codes" dir="ltr">', $html);
        foreach ($codes as $code) {
            $this->assertStringContainsString('<li><code>'.$code.'</code></li>', $html);
        }
        $this->assertStringContainsString('data-copy="#recovery-codes" hidden', $html);
        $this->assertStringContainsString('10 codes, each works once.', $html);
        $this->assertStringContainsString('tag-danger">0 unused recovery codes left.', $html);
    }

    public function test_the_remaining_recovery_codes_use_plural_forms(): void
    {
        $user = $this->makeUser();
        $this->enableTotp($user);
        DB::insert("INSERT INTO user_recovery_codes (user_id, code_hash) VALUES (?, decode(?, 'hex'))", [$user->id, hash('sha256', 'one-code')]);
        $this->signIn($user);
        $this->assertStringContainsString('1 unused recovery code left.', $this->page('/account/2fa'));
    }

    public function test_staff_cannot_reach_the_turn_off_form(): void
    {
        $this->signIn($this->staff());
        $html = $this->page('/account/2fa');
        $this->assertStringContainsString($this->t('account.two_factor.staff_required'), $html);
        $this->assertStringNotContainsString('id="disable-code"', $html);
        $this->assertStringContainsString('id="recovery-code" name="code"', $html);
    }

    public function test_a_new_api_key_is_shown_once_with_its_header_and_revoke_prompts_name_each_key(): void
    {
        Http::fake([self::CORE.'/account/api-keys' => Http::response(['items' => [
            ['id' => '0199a2e0-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'name' => 'laptop "work" <b>', 'prefix' => 'doxland_AbCd', 'created_at' => '2026-10-31T09:00:00Z', 'last_used_at' => null],
        ]])]);
        $this->signIn($this->makeUser());
        $this->withSession([ApiKeyController::KEY_FLASH => self::KEY]);
        $html = $this->page('/account/api-keys');
        $this->assertStringContainsString('<pre class="secret" id="new-api-key" dir="ltr">'.self::KEY.'</pre>', $html);
        $this->assertStringContainsString('<code class="wrap-any" dir="ltr">Authorization: Bearer '.self::KEY.'</code>', $html);
        $this->assertStringContainsString('data-confirm="revoke the key &quot;laptop &quot;work&quot; &lt;b&gt;&quot;? programs that use it stop working."', $html);
        $this->assertStringContainsString('aria-label="revoke laptop &quot;work&quot; &lt;b&gt;"', $html);
        $this->assertStringContainsString('<code class="meta" dir="ltr">doxland_AbCd…</code>', $html);
        $this->assertStringContainsString('last used never', $html);
    }

    public function test_sessions_mark_the_current_one_and_name_the_others_in_the_prompt(): void
    {
        $user = $this->makeUser();
        $this->registerSession($user);
        $this->signIn($user);
        $html = $this->page('/account/sessions');
        $this->assertSame(1, mb_substr_count($html, '<strong>this device</strong>'));
        $this->assertSame(1, mb_substr_count($html, '<li class="acct-line acct-current">'));
        $this->assertSame(1, mb_substr_count($html, 'class="linkish" aria-label="sign out '));
        $this->assertStringContainsString('<fieldset class="zone zone-danger">', $html);
        $this->assertMatchesRegularExpression('#action="http://127.0.0.1/account/sessions/revoke-all" class="inline-act" data-clear-drafts>#', $html);
    }

    public function test_deleting_the_account_needs_the_exact_username_and_a_confirmation(): void
    {
        $user = $this->makeUser('del_me_01');
        $this->signIn($user);
        $html = $this->page('/account/delete');
        $this->assertStringContainsString('name="username" required maxlength="24" pattern="del_me_01"', $html);
        $this->assertStringContainsString('type del_me_01 exactly to confirm.', $html);
        $this->assertStringContainsString('name="confirm" value="1" required', $html);
        $this->assertStringContainsString('<button type="submit" class="sr-only" disabled tabindex="-1" aria-hidden="true"></button>', $html);
        $this->assertStringContainsString('class="btn danger" data-confirm="'.e($this->t('account.delete.submit_confirm')).'"', $html);
    }

    public function test_staff_see_why_their_account_cannot_be_deleted(): void
    {
        $this->signIn($this->staff());
        $html = $this->page('/account/delete');
        $this->assertStringContainsString(e($this->t('account.delete.blocked_staff')), $html);
        $this->assertStringNotContainsString('name="username"', $html);
    }

    public function test_account_pages_follow_the_language_and_direction_of_the_user(): void
    {
        $user = $this->makeUser();
        User::query()->whereKey($user->id)->update(['locale' => 'tr']);
        $this->signIn($user->refresh());
        $html = $this->page('/account/2fa');
        $this->assertStringContainsString('<html lang="tr" dir="ltr" data-theme="classic" ', $html);
        $this->assertStringContainsString('iki adımlı giriş', $html);
        $this->assertStringContainsString('[ ] kapalı', $html);

        User::query()->whereKey($user->id)->update(['locale' => 'ar']);
        $this->signIn($user->refresh());
        $html = $this->page('/account/password');
        $this->assertStringContainsString('<html lang="ar" dir="rtl" data-theme="classic" ', $html);
        $this->assertStringNotContainsString('account.', $html);
    }

    private function page(string $path): string
    {
        return (string) $this->get($path)->assertOk()->getContent();
    }
}
