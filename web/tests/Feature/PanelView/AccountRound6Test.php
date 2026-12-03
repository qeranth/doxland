<?php

declare(strict_types=1);

namespace Tests\Feature\PanelView;

use App\Auth\TwoFactorState;
use App\Core\Data\Badge;
use App\Core\Data\Banner;
use App\Core\Data\NotificationPrefs;
use App\Core\Data\Person;
use App\Models\User;
use App\Support\I18n\Locales;
use Carbon\CarbonImmutable;
use Illuminate\Support\Facades\Http;
use Tests\Feature\PanelView\Concerns\RendersPanels;
use Tests\TestCase;

final class AccountRound6Test extends TestCase
{
    use RendersPanels;

    private User $user;

    protected function setUp(): void
    {
        parent::setUp();
        $this->withoutVite();
        Http::fake(['*' => Http::response(['error' => ['code' => 'unavailable']], 503)]);
        $this->app->setLocale('en');
        $this->app['request']->setLaravelSession($this->app['session.store']);
        CarbonImmutable::setTestNow('2026-11-05T12:00:00Z');
        $this->user = new User;
        $this->user->forceFill(['id' => self::USER_ID, 'username' => 'ayla_dev', 'role' => 'user', 'locale' => 'en', 'created_at' => '2026-11-03T00:00:00Z']);
        $this->actingAs($this->user);
        $this->app['request']->setUserResolver(fn (): User => $this->user);
    }

    protected function tearDown(): void
    {
        CarbonImmutable::setTestNow();
        parent::tearDown();
    }

    public function test_the_account_head_has_five_tabs_and_a_more_menu_with_delete_last(): void
    {
        $html = $this->render('account.security', ['security' => self::security()]);
        $this->assertStringContainsString('<p class="acct-id"><bdi class="acct-name">ayla_dev</bdi>', $html);
        foreach (['overview', 'pastes', 'profile page', 'notifications', 'security'] as $tab) {
            $this->assertStringContainsString('><span class="bk" aria-hidden="true">[&nbsp;</span>'.$tab.'<span class="bk" aria-hidden="true">&nbsp;]</span></a>', $html);
        }
        $this->assertMatchesRegularExpression('#<li\s+class="panel-wide"\s*><a href="http://127\.0\.0\.1/account/security"\s+aria-current="page"\s*><span class="bk" aria-hidden="true">\[&nbsp;</span>security<span class="bk" aria-hidden="true">&nbsp;\]</span></a></li>#', $html);
        $this->assertMatchesRegularExpression('#<summary aria-haspopup="true" class="panel-current-narrow"><span\s*><span class="bk" aria-hidden="true">\[&nbsp;</span>more&nbsp;<span class="caret" aria-hidden="true">v</span><span class="bk" aria-hidden="true">&nbsp;\]</span></span></summary>#', $html);
        $menu = $this->between($html, '<details class="menu panel-more">', '</ul>');
        $this->assertMatchesRegularExpression('#<li class="sep" role="separator"></li>\s*<li><a class="danger" href="http://127\.0\.0\.1/account/delete"\s*>delete account</a></li>\s*$#', $menu);
        $this->assertSame(1, mb_substr_count($menu, 'class="danger"'));
    }

    public function test_a_section_inside_the_menu_names_itself_in_the_wide_summary_and_phones_read_more(): void
    {
        $html = $this->render('account.badges', ['badges' => []]);
        $this->assertMatchesRegularExpression('#<summary aria-haspopup="true" class="current"><span\s+class="panel-wide-text"\s*><span class="bk" aria-hidden="true">\[&nbsp;</span>badges&nbsp;<span class="caret" aria-hidden="true">v</span><span class="bk" aria-hidden="true">&nbsp;\]</span></span><span\s+class="panel-narrow-text"\s*><span class="bk" aria-hidden="true">\[&nbsp;</span>more&nbsp;<span class="caret" aria-hidden="true">v</span><span class="bk" aria-hidden="true">&nbsp;\]</span></span></summary>#', $html);
        $this->assertMatchesRegularExpression('#<li><a href="http://127\.0\.0\.1/account/badges"\s+aria-current="page"\s*>badges</a></li>#', $html);
    }

    public function test_the_overview_shows_every_block_and_degrades_a_missing_one(): void
    {
        $html = $this->render('account.overview', [
            'user' => $this->user,
            'blocks' => [
                'pastes' => ['pastes' => 24, 'saved' => 3, 'collections' => 1],
                'profile' => ['bio' => 'none', 'banner' => null],
                'notifications' => NotificationPrefs::fromArray(['site' => ['comment', 'reply', 'mention', 'message', 'group'], 'telegram' => [], 'telegram_linked' => false]),
                'security' => ['twoFactor' => TwoFactorState::Off, 'devices' => 2, 'passkeys' => 0],
                'telegram' => null,
                'rank' => ['rank' => null, 'since' => null],
            ],
            'prefs' => ['theme' => 'green', 'themes' => ['classic', 'green'], 'shortcuts' => true],
            'locales' => $this->app->make(Locales::class)->all(),
        ]);
        $this->assertStringContainsString('24 pastes · 3 saved · 1 collection', $html);
        $this->assertStringContainsString('about you: not set · banner: not set', $html);
        $this->assertStringContainsString('on this site: 3 of 14 · telegram: not linked', $html);
        $this->assertStringContainsString('two-step sign-in: off</span> <a href="http://127.0.0.1/account/2fa">[&nbsp;turn on&nbsp;]', $html);
        $this->assertStringContainsString('2 signed-in devices', $html);
        $this->assertSame(1, mb_substr_count($html, self::line('account.common.unavailable')));
        $this->assertStringContainsString('<option value="green" selected>green crt</option>', $html);
        $this->assertStringNotContainsString('value="amber"', $html);
        $this->assertStringContainsString(self::line('account.profile.theme_rank'), $html);
        $this->assertStringContainsString('<input type="checkbox" name="shortcuts" value="1" aria-describedby="shortcuts-hint" checked>', $html);
        $this->assertSame(1, self::primaryButtons($html));
        $this->assertStringContainsString('href="http://127.0.0.1/ranks">[&nbsp;see ranks&nbsp;]', $html);
    }

    public function test_notification_settings_are_a_matrix_with_a_disabled_telegram_column_when_unlinked(): void
    {
        $unlinked = $this->render('account.notifications', ['prefs' => NotificationPrefs::fromArray(['site' => ['reply'], 'telegram' => ['reply'], 'telegram_linked' => false])]);
        $this->assertSame(16, mb_substr_count($unlinked, '<div class="cm-row" role="group"'));
        $this->assertSame(16, mb_substr_count($unlinked, 'name="telegram[]"'));
        $this->assertSame(16, preg_match_all('#name="telegram\[\]" value="[a-z_]+"\s+disabled#', $unlinked));
        $this->assertSame(14, mb_substr_count($unlinked, 'name="site[]"'));
        $this->assertSame(0, preg_match_all('#name="site\[\]" value="(?:message|group)"#', $unlinked));
        $this->assertSame(1, preg_match_all('#name="site\[\]" value="friend"#', $unlinked));
        $this->assertStringContainsString('<input type="checkbox" name="site[]" value="reply" checked>', $unlinked);
        $this->assertStringNotContainsString('value="reply" checked disabled', $unlinked);
        $this->assertStringContainsString('telegram is not linked. <a class="nowrap" href="http://127.0.0.1/account/telegram">[&nbsp;link telegram&nbsp;]</a>', $unlinked);
        $linked = $this->render('account.notifications', ['prefs' => NotificationPrefs::fromArray(['site' => [], 'telegram' => ['mention'], 'telegram_linked' => true])]);
        $this->assertStringContainsString('name="telegram[]" value="mention" checked', $linked);
        $this->assertStringNotContainsString('disabled', $linked);
        $this->assertSame(1, self::primaryButtons($linked));
    }

    public function test_security_lists_four_lines_and_hides_passkeys_when_unavailable(): void
    {
        $html = $this->render('account.security', ['security' => self::security()]);
        $this->assertStringContainsString('password: changed <time', $html);
        $this->assertStringContainsString('passkeys: 1', $html);
        $this->assertStringContainsString('signed-in devices: 2', $html);
        $html = $this->render('account.security', ['security' => ['passwordChangedAt' => null, 'twoFactor' => TwoFactorState::On, 'passkeys' => null, 'devices' => 1]]);
        $this->assertStringNotContainsString('passkeys:', $html);
        $this->assertStringContainsString('two-step sign-in: on</span> <a href="http://127.0.0.1/account/2fa">[&nbsp;manage&nbsp;]', $html);
    }

    public function test_badges_show_earned_ones_first_and_the_rules_of_the_rest(): void
    {
        $html = $this->render('account.badges', ['badges' => [Badge::fromArray(['badge' => 'contest_winner', 'times' => 2, 'earned_at' => '2026-11-02T12:00:00Z'])]]);
        $this->assertStringContainsString('{contest winner ×2}', $html);
        $this->assertStringContainsString('badges you can still earn', $html);
        $this->assertSame(12, mb_substr_count($this->between($html, 'cm-badges-missing', '</ul>'), '<li>'));
    }

    public function test_blocked_people_can_be_unblocked_and_the_empty_list_says_so(): void
    {
        $html = $this->render('account.blocked', ['items' => [Person::fromArray(['user_id' => self::USER_ID, 'username' => 'troll_42', 'rank' => null, 'since' => '2026-11-03T12:00:00Z'])], 'next' => null]);
        $this->assertStringContainsString('action="http://127.0.0.1/u/troll_42/unblock"', $html);
        $this->assertStringContainsString('aria-label="unblock troll_42"', $html);
        $empty = $this->render('account.blocked', ['items' => [], 'next' => null]);
        $this->assertStringContainsString(e(self::line('community.blocked.empty')), $empty);
    }

    public function test_my_pastes_show_who_can_see_each_and_never_a_protected_title(): void
    {
        $pastes = [
            self::paste(['visibility' => 'public']),
            self::paste(['id' => 'Zz9yX8wV7uT6', 'visibility' => 'private', 'encrypted' => true, 'title' => '', 'syntax' => 'text', 'e2e' => ['v' => 2, 'id' => str_repeat('A', 43), 'mode' => 'key']]),
            self::paste(['id' => 'Hh1hH2hH3hH4', 'visibility' => 'unlisted', 'status' => 'hidden', 'title' => self::HOSTILE]),
        ];
        $html = $this->render('account.pastes', ['pastes' => $pastes, 'next' => null, 'first' => true]);
        $this->assertStringContainsString('<span>everyone</span>', $html);
        $this->assertStringContainsString('<span>only me</span>', $html);
        $this->assertMatchesRegularExpression('#<li\s+data-vault-paste="Zz9yX8wV7uT6"#', $html);
        $this->assertStringContainsString('<span data-vault-title>encrypted title</span>', $html);
        $this->assertStringContainsString('<div class="acct-keyring" data-keyring-locked hidden>', $html);
        $this->assertStringContainsString('hidden by the moderators', $html);
        $this->assertStringContainsString('href="http://127.0.0.1/p/Hh1hH2hH3hH4/appeal">[&nbsp;ask for a review&nbsp;]', $html);
        $this->assertEscaped($html);
        $this->assertMatchesRegularExpression('#\s+aria-current="page"\s*>\[&nbsp;my pastes&nbsp;\]#', $html);
    }

    public function test_an_empty_paste_list_offers_a_new_paste(): void
    {
        $html = $this->render('account.pastes', ['pastes' => [], 'next' => null, 'first' => true]);
        $this->assertStringContainsString(e(self::line('account.pastes.empty')), $html);
        $this->assertStringContainsString('href="http://127.0.0.1/new">[&nbsp;new paste&nbsp;]', $html);
        $this->assertStringNotContainsString('data-keyring-locked', $html);
    }

    public function test_the_profile_page_explains_what_each_rank_unlocks(): void
    {
        $user = $this->render('account.showcase', self::showcase(null, false));
        $this->assertStringContainsString(e(self::line('account.showcase.banner_rank')), $user);
        $this->assertSame(1, mb_substr_count($user, self::line('account.showcase.bio_rank')));
        $this->assertStringNotContainsString('pins-title', $user);
        $this->assertStringNotContainsString('<textarea', $user);
        $this->assertStringContainsString('[&nbsp;see ranks&nbsp;]', $user);
        $rich = $this->render('account.showcase', self::showcase('rich', true, Banner::fromArray(['text' => '/\\_/\\', 'state' => 'pending'])));
        $this->assertStringContainsString('<textarea id="banner-content" name="content" rows="12" cols="80"', $rich);
        $this->assertStringContainsString('state: being checked', $rich);
        $this->assertStringContainsString('data-banner-insert data-banner-source="#banner-preview" data-banner-target="#banner-content" hidden', $rich);
        $this->assertStringContainsString('action="http://127.0.0.1/account/showcase/banner/delete"', $rich);
        $this->assertSame(1, self::primaryButtons($rich));
    }

    public function test_password_forms_never_name_the_password_and_need_javascript_to_submit(): void
    {
        $this->app['auth']->forgetGuards();
        $login = $this->render('account.login', ['passkeyOptions' => null]);
        $this->assertMatchesRegularExpression('#<input type="password" id="password" required maxlength="1024" autocomplete="current-password" data-account-password\s*>#', $login);
        $this->assertStringContainsString('<input type="hidden" name="password_proof" value="">', $login);
        $this->assertStringContainsString('class="btn primary" data-account-submit="data-account-submit" hidden="hidden">[&nbsp;sign in&nbsp;]</button>', $login);
        $this->assertStringContainsString('<noscript><div class="after"><p class="notice notice-info">[*] '.e(self::line('account.auth.nojs')).'</p></div></noscript>', $login);
        $this->assertStringNotContainsString('name="legacy_upgrade"', $login);
        $legacy = $this->render('account.login', ['passkeyOptions' => null, 'legacyUpgrade' => true]);
        $this->assertStringContainsString('<input type="hidden" name="legacy_upgrade" value="1">', $legacy);
        $this->assertStringContainsString(self::line('account.login.legacy_upgrade'), $legacy);
        foreach ([$login, $legacy] as $html) {
            $this->assertDoesNotMatchRegularExpression('#<input type="password"[^>]*\bname=#', $html);
        }
    }

    public function test_registration_asks_to_confirm_that_lost_passwords_are_lost(): void
    {
        $this->app['auth']->forgetGuards();
        $html = $this->render('account.register', ['challenge' => null, 'userId' => self::USER_ID]);
        $this->assertDoesNotMatchRegularExpression('#<input type="password"[^>]*\bname=#', $html);
        $this->assertStringContainsString('data-account-password="new"', $html);
        $this->assertStringContainsString('data-account-password="repeat"', $html);
        $this->assertStringContainsString('<input type="hidden" name="vault_wrap" value="">', $html);
        $this->assertStringContainsString('<input type="hidden" name="user_id" value="'.self::USER_ID.'">', $html);
        $this->assertStringContainsString('<input type="checkbox" name="no_reset" value="1" required aria-describedby="no-reset', $html);
        $this->assertStringContainsString(self::line('account.register.no_reset'), $html);
        $this->assertSame(1, self::primaryButtons($html));
    }

    public function test_changing_the_password_derives_three_values_in_the_browser(): void
    {
        $html = $this->render('account.password', ['keyring' => ['user' => self::USER_ID, 'wrap' => null, 'version' => 1]]);
        foreach (['current_password_proof', 'new_password_proof', 'vault_wrap'] as $field) {
            $this->assertStringContainsString('<input type="hidden" name="'.$field.'" value="">', $html);
        }
        $this->assertDoesNotMatchRegularExpression('#<input type="password"[^>]*\bname=#', $html);
        $this->assertStringContainsString('<script type="application/json" id="doxland-keyring"', $html);
        $this->assertStringContainsString('data-account-keys="password"', $html);
    }

    public function test_two_step_sign_in_offers_recovery_codes_behind_a_disclosure(): void
    {
        $this->app['auth']->forgetGuards();
        $html = $this->render('account.login-2fa', ['hasTotp' => true, 'passkeyOptions' => null]);
        $this->assertStringContainsString('inputmode="numeric" pattern="[0-9 ]{6,7}" maxlength="7" autocomplete="one-time-code"', $html);
        $this->assertMatchesRegularExpression('#<details class="more"\s*>#', $html);
        $this->assertSame(1, self::primaryButtons($html));
        $recovery = $this->render('account.login-2fa', ['hasTotp' => false, 'passkeyOptions' => null]);
        $this->assertStringContainsString('<details class="more"  open >', $recovery);
        $this->assertStringNotContainsString('inputmode="numeric"', $recovery);
    }

    /** @return array{twoFactor: TwoFactorState, passkeys: int|null, devices: int, passwordChangedAt: CarbonImmutable|null} */
    private static function security(): array
    {
        return ['twoFactor' => TwoFactorState::Off, 'passkeys' => 1, 'devices' => 2, 'passwordChangedAt' => CarbonImmutable::parse('2026-11-01T00:00:00Z')];
    }

    /** @return array<string, mixed> */
    private static function showcase(?string $rank, bool $canBanner, ?Banner $banner = null): array
    {
        return ['rank' => $rank, 'bio' => null, 'bioToken' => null, 'bannerToken' => null, 'pins' => [], 'candidates' => [], 'banner' => $banner, 'canBanner' => $canBanner];
    }

    private function between(string $html, string $start, string $end): string
    {
        $from = mb_strpos($html, $start);
        $this->assertIsInt($from, $start);
        $to = mb_strpos($html, $end, $from);
        $this->assertIsInt($to, $end);

        return mb_substr($html, $from, $to - $from);
    }
}
