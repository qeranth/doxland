<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\Core\Data\Page;
use App\Models\User;
use App\View\Composers\SiteComposer;
use Illuminate\Support\Facades\Http;
use Symfony\Component\HttpKernel\Exception\NotFoundHttpException;
use Tests\Feature\View\Concerns\RendersPages;
use Tests\TestCase;

final class LayoutTest extends TestCase
{
    use RendersPages;

    /**
     * @param  array<string, string>  $cookies
     * @param  array<string, mixed>  $extra
     */
    private function search(?User $user = null, array $cookies = [], bool $session = true, string $locale = 'en', array $extra = []): string
    {
        return $this->page('/search', 'search.form', ['query' => '', 'kind' => null] + $extra, $user, $cookies, $session, $locale);
    }

    private function island(string $html, string $id): mixed
    {
        $this->assertSame(1, preg_match('#<script type="application/json" id="'.$id.'" nonce="[A-Za-z0-9+/=]*">([^<]*)</script>#', $html, $match));

        return json_decode($match[1], true, 8, JSON_THROW_ON_ERROR);
    }

    public function test_inner_pages_get_the_compact_header_with_three_main_items_and_a_separate_account_nav(): void
    {
        $html = $this->search();
        $this->assertSame(1, self::nodes($html, '//header[@class="site-head compact"]/a[@class="brand" and @href="http://127.0.0.1" and @aria-label="doxland, home"]/pre[contains(@class, "banner-sm") and @aria-hidden="true" and @dir="ltr"]'));
        $this->assertSame(1, self::nodes($html, '//header//h1[@class="sr-only" and text()="doxland"]'));
        $this->assertSame(['main', 'account'], self::texts($html, '//header//nav/@aria-label'));
        $this->assertSame(['[ new paste ]', '[ browse ]', '[ search ]'], self::texts($html, '//nav[@class="nav-main"]//a/span[@class="nav-l"]/span[@class="nav-t"]'));
        $this->assertSame(['[ new paste ]', '[ browse ]', '[ search ]'], self::texts($html, '//nav[@class="nav-main"]//a/span[@class="nav-l"]/span[@class="nav-w" and @aria-hidden="true"]'));
        $this->assertSame(['new', 'browse', 'search'], self::texts($html, '//nav[@class="nav-main"]//a/@data-nav'));
        $this->assertSame(1, self::nodes($html, '//nav[@class="nav-main"]//a[@class="primary" and @href="http://127.0.0.1/new"]'));
        $this->assertSame(['search'], self::texts($html, '//nav[@class="nav-main"]/@data-box'));
        $this->assertSame(['[ search ]'], self::texts($html, '//header//a[@aria-current="page"]//span[@class="nav-t"]'));
        $this->assertSame(['[ sign in ]'], self::texts($html, '//nav[@class="nav-acct"]//a'));
        $this->assertSame(0, self::nodes($html, '//header//pre[contains(@class, "banner-lg")]'));
        $this->assertStringNotContainsString('[&nbsp;api&nbsp;]', self::between($html, '<header', '</header>'));
    }

    public function test_browse_is_current_on_every_browse_tab_and_the_archive(): void
    {
        $html = $this->page('/archive', 'archive', ['page' => new Page([], null), 'isFirst' => true, 'next' => null, 'kind' => null,
            'kindFilter' => [['kind' => 'all', 'url' => 'http://127.0.0.1/archive', 'current' => true]]]);
        $this->assertSame(['[ browse ]'], self::texts($html, '//header//a[@aria-current="page"]//span[@class="nav-t"]'));
        $this->assertSame(['browse'], self::texts($html, '//nav[@class="nav-main"]/@data-box'));
        $this->assertSame(['browse'], self::texts($html, '//main/@data-tabs'));
        $this->assertSame(['browse'], self::texts($html, '//main//nav[contains(@class, "tabs")]/@data-tabs'));
        $this->assertSame(['every public paste ->'], self::texts($html, '//nav[contains(@class, "tabs")]//a[@aria-current="page"]'));
        $this->assertSame(0, self::nodes($html, '//thead'));
    }

    public function test_guests_get_null_identity_and_the_free_themes(): void
    {
        $html = $this->search();
        $this->assertNull($this->island($html, 'doxland-me'));
        $this->assertSame(['theme' => 'classic', 'themes' => ['classic', 'green'], 'shortcuts' => true], $this->island($html, 'doxland-prefs'));
        $this->assertSame(1, preg_match('#<html lang="en" dir="ltr" data-theme="classic"\s+data-nav="off"\s+data-role="guest"\s*>#', $html));
        $this->assertStringNotContainsString('data-rank=', self::between($html, '<html', '>'));
        $this->assertStringNotContainsString('name="doxland-session"', $html);
        $this->assertSame(1, self::nodes($html, '//div[@class="nav-progress" and @aria-hidden="true"]'));
        $this->assertSame(1, self::nodes($html, '//p[@id="nav-status" and @role="status" and @aria-live="polite"]'));
        $this->assertStringContainsString('<meta name="theme-color" content="#000000">', $html);
        $this->assertStringContainsString('<div id="toasts" role="status" aria-live="polite" aria-atomic="true"></div>', $html);
    }

    public function test_the_theme_cookie_is_honoured_only_for_free_themes_without_a_paid_rank(): void
    {
        $green = $this->search(cookies: ['doxland_theme' => 'green']);
        $this->assertStringContainsString('data-theme="green"', $green);
        $this->assertStringContainsString('<meta name="theme-color" content="#020c05">', $green);
        $this->assertStringContainsString('data-theme="classic"', $this->search(cookies: ['doxland_theme' => 'amber']));
        $this->assertStringContainsString('data-theme="classic"', $this->search(cookies: ['doxland_theme' => '"><script>']));
        $keysOff = $this->island($this->search(cookies: ['doxland_keys' => '0']), 'doxland-prefs');
        $this->assertIsArray($keysOff);
        $this->assertFalse($keysOff['shortcuts']);
        $this->useRank('rich');
        $user = self::user();
        $user->forceFill(['theme' => 'amber', 'shortcuts' => false]);
        $rich = $this->search($user);
        $this->assertStringContainsString('data-theme="amber"', $rich);
        $this->assertSame(['theme' => 'amber', 'themes' => ['classic', 'green', 'amber', 'ice', 'white'], 'shortcuts' => false], $this->island($rich, 'doxland-prefs'));
        $this->useRank(null);
        $this->assertStringContainsString('data-theme="classic"', $this->search($user));
    }

    public function test_signed_in_visitors_get_the_inbox_count_and_the_account_menu(): void
    {
        $this->core('GET /me/counts', Http::response(['notifications' => 3, 'messages' => null, 'groups' => null, 'friend_requests' => 0, 'crew_requests' => 0]));
        $this->useRank('elite');
        $html = $this->search(self::user('admin', 'zoe_writes'));
        $this->assertSame(1, self::nodes($html, '//nav[@class="nav-acct"]/ul/li[@class="acct-inbox"]/a[@href="http://127.0.0.1/inbox" and @aria-label="inbox, 3 unread"]/span[@data-inbox-count and @data-count-url="http://127.0.0.1/inbox/count" and not(@hidden) and text()="3"]'));
        $this->assertSame(1, self::nodes($html, '//details[contains(@class, "menu-me")]/summary[@aria-label="my account, 3 unread"]/span[@class="me-l"]/span[@class="inbox-n me-n" and @data-inbox-count and @aria-hidden="true" and not(@hidden) and not(@data-count-url) and text()="3"]'));
        $this->assertSame(['[ me v ]'], self::labels($html, '//details[contains(@class, "menu-me")]/summary'));
        $this->assertSame(['[ me3 v ]'], self::texts($html, '//details[contains(@class, "menu-me")]/summary'));
        $this->assertSame(3, self::nodes($html, '//*[@data-inbox-count]'));
        $this->assertSame(1, self::nodes($html, '//*[@data-count-url]'));
        $this->assertSame(['inbox3', 'zoe_writes [elite]', 'my pastes', 'my profile', 'messages', 'friends', 'groups', 'saved', 'settings', 'moderation', '', 'sign out'], self::texts($html, '//details[contains(@class, "menu-me")]/ul/li'));
        $this->assertSame(1, self::nodes($html, '//details[contains(@class, "menu-me")]/ul/li[1][@class="menu-inbox"]/a[@href="http://127.0.0.1/inbox" and not(@aria-current)]/span[@data-inbox-count and text()="3"]'));
        $this->assertSame(1, self::nodes($html, '//details[contains(@class, "menu-me")]//form[@method="post" and @action="http://127.0.0.1/logout" and @data-clear-drafts and @data-nav="reload"]/input[@name="_token"]'));
        config(['doxland.messages' => 'off']);
        $this->assertSame(['inbox3', 'zoe_writes [elite]', 'my pastes', 'my profile', 'friends', 'saved', 'settings', 'moderation', '', 'sign out'], self::texts($this->search(self::user('admin', 'zoe_writes')), '//details[contains(@class, "menu-me")]/ul/li'));
        config(['doxland.messages' => 'on']);
        $this->assertSame(['username' => 'zoe_writes', 'rank' => 'elite', 'joined' => '2026-10-01', 'staff' => true, 'role' => 'admin', 'crew' => null], $this->island($html, 'doxland-me'));

        $this->core('GET /me/counts', Http::response(['notifications' => 120, 'messages' => null, 'groups' => null, 'friend_requests' => 0, 'crew_requests' => 0]));
        $this->assertSame(['99+', '99+', '99+'], self::texts($this->search(self::user()), '//span[@data-inbox-count]'));
        $this->core('GET /me/counts', Http::response(['notifications' => 0, 'messages' => null, 'groups' => null, 'friend_requests' => 0, 'crew_requests' => 0]));
        $none = $this->search(self::user());
        $this->assertSame(3, self::nodes($none, '//span[@data-inbox-count and @hidden]'));
        $this->assertSame(0, self::nodes($none, '//details[contains(@class, "menu-me")]/summary[@aria-label]'));
        $this->core('GET /me/counts', Http::response(['notifications' => -1, 'messages' => null, 'groups' => null, 'friend_requests' => 0, 'crew_requests' => 0]));
        $quiet = $this->search(self::user());
        $this->assertSame(3, self::nodes($quiet, '//span[@data-inbox-count and @hidden]'));
        $this->assertSame(0, self::nodes($quiet, '//details[contains(@class, "menu-me")]//a[contains(@href, "/admin")]'));
    }

    public function test_the_footer_splits_everyone_developers_and_preferences(): void
    {
        config(['doxland.tg.channel_username' => 'doxlandnet']);
        $html = $this->search();
        $footer = self::between($html, '<footer', '</footer>').'</footer>';
        $this->assertSame(['doxland 48,213 pastes 312 today'], self::texts($footer, '//ul[contains(@class, "foot-stats")]'));
        $this->assertSame(['[ terms ]', '[ rules ]', '[ privacy ]', '[ contact ]', '[ ranks ]', '[ telegram ]'], self::texts($footer, '//ul[@class="foot-line"][1]/li/a'));
        $this->assertSame(1, self::nodes($footer, '//ul[@class="foot-line"][1]/li[2]/a[@href="http://127.0.0.1/rules"]'));
        $this->assertSame(['for developers', '[ api ]', '[ cli ]', '[ verify ]', '[ stats ]'], self::texts($footer, '//ul[@class="foot-line"][2]/li'));
        $this->assertSame(1, self::nodes($footer, '//ul[@class="foot-line"][2]/li[1][@class="foot-label"]'));
        $this->assertSame(1, self::nodes($footer, '//a[@href="https://t.me/doxlandnet" and @rel="noopener noreferrer"]'));
        $this->assertSame(['[ classic ]', '[ green ]'], self::texts($footer, '//form[@data-theme-form and @action="http://127.0.0.1/prefs/theme"]/button[@name="theme"]'));
        $this->assertSame(1, self::nodes($footer, '//button[@value="classic" and @aria-pressed="true"]'));
        $this->assertSame(2, self::nodes($footer, '//form[@data-theme-form]/input[@name="return_to" and @value="/search"]'));
        $this->assertSame(1, self::nodes($footer, '//a[@href="http://127.0.0.1/keyboard"]'));
        $this->assertStringContainsString('<meta name="csrf-token"', $html);
    }

    public function test_pages_without_a_real_session_carry_no_token_and_no_theme_forms_so_the_cache_can_keep_them(): void
    {
        $html = $this->page('/tos', 'pages.tos', [], session: false);
        $this->assertStringNotContainsString('csrf', mb_strtolower($html));
        $this->assertStringNotContainsString('name="_token"', $html);
        $this->assertSame(0, self::nodes($html, '//form[@data-theme-form]'));
        $this->assertSame(1, self::nodes($html, '//footer//a[@href="http://127.0.0.1/keyboard"]'));
    }

    public function test_error_and_home_pages_get_the_full_header_and_right_to_left_locales_mirror(): void
    {
        $html = $this->page('/nowhere', 'errors.404', ['exception' => new NotFoundHttpException]);
        $this->assertSame(1, self::nodes($html, '//header[@class="site-head full"]/pre[contains(@class, "banner-lg")]'));
        $this->assertSame(1, self::nodes($html, '//header//p[@class="tagline" and @data-tagline]'));
        $this->assertSame(1, self::nodes($html, '//header[@class="site-head full"]/h1[@class="sr-only"]/following-sibling::a[1][@class="brand" and @aria-label="doxland, home"]/pre[@class="banner banner-sm"]/following-sibling::pre[@class="banner banner-xs"]'));
        $this->assertSame(1, self::nodes($html, '//header[@class="site-head full"]/div[@class="navs"]/nav[@class="nav-main"]/following-sibling::nav[@class="nav-acct"]'));
        $this->assertSame(1, self::nodes($html, '//header[@class="site-head full"]/a[@class="brand"]/following-sibling::pre[contains(@class, "banner-lg")]/following-sibling::p[@class="tagline"]'));
        $rtl = $this->search(locale: 'ar');
        $this->assertStringContainsString('<html lang="ar" dir="rtl" data-theme="classic"', $rtl);
        $this->assertSame(1, mb_substr_count($rtl, 'dir="rtl"'));
    }

    public function test_preview_card_tags_appear_only_with_card_data_and_stay_escaped(): void
    {
        $plain = $this->search();
        $this->assertStringContainsString('<meta property="og:title" content="doxland">', $plain);
        $this->assertStringContainsString('<meta property="og:image" content="http://127.0.0.1/og/default.png">', $plain);
        $this->assertSame(1, mb_substr_count($plain, 'og:image"'));
        $card = $this->search(extra: ['og' => ['title' => '"><script>x</script>', 'description' => 'zoe · 2 hours ago', 'image' => 'https://doxland.example/og/p/Ab3dE5gH9jK1.png']]);
        $this->assertStringContainsString('<meta property="og:title" content="&quot;&gt;&lt;script&gt;x&lt;/script&gt;">', $card);
        $this->assertStringContainsString('<meta property="og:image" content="https://doxland.example/og/p/Ab3dE5gH9jK1.png">', $card);
        $this->assertStringContainsString('<meta name="twitter:card" content="summary_large_image">', $card);
        $this->assertSame(1, mb_substr_count($card, 'og:title'));
    }

    public function test_the_client_catalog_island_falls_back_to_a_valid_empty_catalog(): void
    {
        $this->assertJson(SiteComposer::EMPTY_CATALOG);
        $catalog = $this->island($this->search(), 'doxland-i18n');
        $this->assertIsArray($catalog);
        $this->assertSame('en', $catalog['locale']);
    }
}
