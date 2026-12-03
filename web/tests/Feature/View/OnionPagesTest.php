<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\Support\I18n\Locales;
use App\Support\Integrity\IntegrityManifest;
use Tests\Feature\View\Concerns\RendersPages;
use Tests\TestCase;

final class OnionPagesTest extends TestCase
{
    use RendersPages;

    private const HOST = 'qaul2ny2abpwd2zlvy7tgk7ncaxr6cxghr6mvhsvg3epkzkxc5brmcyd.onion';

    private const CLEAR = 'doxland.net';

    private const HOSTILE = '"><script>alert(1)</script><img src=x onerror=y>';

    private const PAGE = '//div[@class="page"]';

    /** @return array{onionHost: string, onionUrl: string, viaOnion: bool, clearHost: string} */
    private static function onion(bool $via = false): array
    {
        return ['onionHost' => self::HOST, 'onionUrl' => 'http://'.self::HOST.'/', 'viaOnion' => $via, 'clearHost' => self::CLEAR];
    }

    /** @return list<string> */
    private static function lines(string $key): array
    {
        $lines = __($key, ['clear' => self::CLEAR]);
        self::assertIsArray($lines, $key);

        return array_values(array_filter($lines, is_string(...)));
    }

    private static function line(string $key): string
    {
        $line = __($key);
        self::assertIsString($line, $key);

        return $line;
    }

    /** @return array<string, mixed> */
    private static function verifyData(): array
    {
        $manifest = IntegrityManifest::parse((string) json_encode([
            'version' => 'r11', 'commit' => str_repeat('a', 40), 'built_at' => '2026-11-12T00:00:00Z',
            'assets' => [['path' => '/build/assets/app-abc.js', 'sha256' => str_repeat('b', 64), 'sri' => 'sha384-'.str_repeat('A', 64)]],
            'digest' => str_repeat('c', 64),
        ]));
        self::assertNotNull($manifest);

        return ['manifest' => $manifest, 'assets' => $manifest->assets, 'digestValid' => true];
    }

    private static function assertSafe(string $html): void
    {
        self::assertStringNotContainsString('<script>alert(1)', $html);
        self::assertStringNotContainsString('<img src=x', $html);
    }

    public function test_the_onion_page_shows_the_whole_address_a_copy_button_and_an_open_link_on_the_clearnet(): void
    {
        $html = $this->page('/onion', 'pages.onion', self::onion());
        $this->assertSame([self::line('public.onion.title')], self::texts($html, self::PAGE.'/h2'));
        $this->assertSame([self::line('public.onion.intro')], self::texts($html, self::PAGE.'/p[@class="lead"]'));
        $this->assertSame([self::HOST], self::texts($html, self::PAGE.'/p/code[@id="onion-address" and @class="wrap-any" and @dir="ltr"]'));
        $this->assertSame(1, self::nodes($html, self::PAGE.'/p[@class="acts"]/button[@type="button" and @class="linkish" and @data-copy="#onion-address" and @hidden]'));
        $this->assertSame(['[ copy ]', '[ copied ]'], self::texts($html, self::PAGE.'/p[@class="acts"]/button//span[@data-label]'));
        $this->assertSame(['[ open in tor browser ]'], self::texts($html, self::PAGE.'/p[@class="acts"]/a[@href="http://'.self::HOST.'/"]'));
        $this->assertSame(0, self::nodes($html, self::PAGE.'//*[contains(@class, "notice")]'));
        $this->assertSame([
            self::line('public.onion.how_title'),
            self::line('public.onion.check_title'),
            self::line('public.onion.rules_title'),
            self::line('public.onion.notes_title'),
        ], self::texts($html, self::PAGE.'/h3'));
        $this->assertSame(self::lines('public.onion.how'), self::texts($html, self::PAGE.'/ul[1]/li'));
        $this->assertSame(self::lines('public.onion.check'), self::texts($html, self::PAGE.'/ul[2]/li'));
        $this->assertSame(self::lines('public.onion.notes'), self::texts($html, self::PAGE.'/ul[3]/li'));
        $this->assertSame([self::line('public.onion.rules_text')], self::texts($html, self::PAGE.'/h3[3]/following-sibling::p[1]'));
        $this->assertSame(['[ verify ]'], self::texts($html, self::PAGE.'/ul[2]/following-sibling::p[1]/a[@href="http://127.0.0.1/verify"]'));
        $this->assertSame(['[ rules ]'], self::texts($html, self::PAGE.'/h3[3]/following-sibling::p[2]/a[@href="http://127.0.0.1/rules"]'));
        $this->assertStringNotContainsString(':clear', $html);
        $this->assertSame(4, mb_substr_count(implode(' ', self::texts($html, self::PAGE)), self::CLEAR));
    }

    public function test_on_the_onion_origin_the_page_says_so_and_offers_no_link_to_itself(): void
    {
        $html = $this->page('/onion', 'pages.onion', self::onion(true));
        $this->assertSame(['[+] you are using the onion address now.'], self::texts($html, self::PAGE.'/p[@class="notice notice-ok" and @role="status"]'));
        $this->assertSame(0, self::nodes($html, self::PAGE.'//a[@href="http://'.self::HOST.'/"]'));
        $this->assertSame(1, self::nodes($html, self::PAGE.'/p[@class="acts"]/button[@data-copy="#onion-address"]'));
        $this->assertSame([self::HOST], self::texts($html, '//code[@id="onion-address"]'));
    }

    public function test_the_onion_page_escapes_every_value_it_is_given(): void
    {
        $html = $this->page('/onion', 'pages.onion', ['onionHost' => self::HOSTILE, 'onionUrl' => self::HOSTILE, 'viaOnion' => false, 'clearHost' => self::HOSTILE]);
        self::assertSafe($html);
        $this->assertSame([self::HOSTILE], self::texts($html, '//code[@id="onion-address"]'));
        $this->assertSame(1, self::nodes($html, self::PAGE.'/p[@class="acts"]/a[@href=\''.self::HOSTILE.'\']'));
        $this->assertSame(4, mb_substr_count(implode(' ', self::texts($html, self::PAGE.'/ul/li')), self::HOSTILE));
        $this->assertStringContainsString(e(self::HOSTILE), $html);
    }

    public function test_the_footer_links_the_onion_page_only_while_an_onion_host_is_configured(): void
    {
        config(['doxland.onion.host' => self::HOST]);
        $on = $this->page('/rules', 'pages.rules', []);
        $this->assertSame(['[ onion ]'], self::texts($on, '//footer/ul[@class="foot-line"][1]/li[last()]/a[@href="http://127.0.0.1/onion"]'));
        $this->assertSame(1, self::nodes($on, '//a[@href="http://127.0.0.1/onion"]'));
        $turkish = $this->page('/rules', 'pages.rules', [], locale: 'tr');
        $this->assertSame(['[ onion ]'], self::texts($turkish, '//footer//a[@href="http://127.0.0.1/onion"]'));
        config(['doxland.onion.host' => null]);
        $off = $this->page('/rules', 'pages.rules', []);
        $this->assertSame(0, self::nodes($off, '//a[contains(@href, "/onion")]'));
        $this->assertStringNotContainsString(self::HOST, $off);
    }

    public function test_the_verify_page_shows_the_onion_address_without_touching_the_digest_check(): void
    {
        $html = $this->page('/verify', 'pages.verify', [...self::verifyData(), 'onionHost' => self::HOST]);
        $this->assertSame(['onion address'], self::texts($html, '//tbody/tr[last()]/th[@scope="row"]'));
        $this->assertSame([self::HOST], self::texts($html, '//tbody/tr[last()]/td/code[@class="wrap-any" and @dir="ltr"]'));
        $this->assertSame(['[ onion ]'], self::texts($html, '//tbody/tr[last()]/td/a[@href="http://127.0.0.1/onion"]'));
        $this->assertSame(2, self::nodes($html, '//code[contains(@class, "verify-digest")]'));
        $this->assertSame(1, self::nodes($html, '//*[@id="verify-digest"]'));
        $this->assertSame(0, self::nodes($html, '//tbody/tr[last()]//*[contains(@class, "verify-digest") or @id]'));
        $off = $this->page('/verify', 'pages.verify', [...self::verifyData(), 'onionHost' => null]);
        $this->assertSame(4, self::nodes($off, '//table[not(@data-verify-assets)]/tbody/tr'));
        $this->assertStringNotContainsString('onion', implode(' ', self::texts($off, '//main')));
        $older = $this->page('/verify', 'pages.verify', self::verifyData());
        $this->assertSame(4, self::nodes($older, '//table[not(@data-verify-assets)]/tbody/tr'));
        $hostile = $this->page('/verify', 'pages.verify', [...self::verifyData(), 'onionHost' => self::HOSTILE]);
        self::assertSafe($hostile);
        $this->assertSame([self::HOSTILE], self::texts($hostile, '//tbody/tr[last()]/td/code'));
    }

    public function test_privacy_and_rules_say_that_they_hold_on_the_onion_address_too(): void
    {
        $privacy = $this->page('/privacy', 'pages.privacy', []);
        $paragraphs = self::lines('public.privacy.sections.2.paragraphs');
        $this->assertSame('ip addresses', self::line('public.privacy.sections.2.title'));
        $this->assertCount(3, $paragraphs);
        $this->assertSame('on our onion address we never see your ip address at all: tor gives us a separate number for each connection path instead, and we treat that number like an ip address, as described above.', $paragraphs[2]);
        $this->assertSame($paragraphs, self::texts($privacy, self::PAGE.'/h3[.="ip addresses"]/following-sibling::p[position() <= 3]'));
        $rules = $this->page('/rules', 'pages.rules', []);
        $items = self::texts($rules, self::PAGE.'/h3[.="you are responsible"]/following-sibling::ul[1]/li');
        $this->assertCount(4, $items);
        $this->assertSame('these rules apply in the same way on our onion address.', $items[3]);
        $turkish = $this->page('/rules', 'pages.rules', [], locale: 'tr');
        $this->assertContains('bu kurallar onion adresimizde de aynen geçerlidir.', self::texts($turkish, self::PAGE.'/h3[.="sorumluluk sizde"]/following-sibling::ul[1]/li'));
    }

    public function test_every_locale_renders_the_onion_page_whole_with_the_clearnet_name_filled_in(): void
    {
        config(['doxland.onion.host' => self::HOST]);
        $codes = app(Locales::class)->codes();
        $this->assertCount(27, $codes);
        foreach ($codes as $code) {
            $html = $this->page('/onion', 'pages.onion', self::onion(), locale: $code);
            $this->assertStringContainsString('<html lang="'.$code.'"', $html, $code);
            $this->assertSame([self::line('public.onion.title')], self::texts($html, self::PAGE.'/h2'), $code);
            $this->assertSame(4, self::nodes($html, self::PAGE.'/h3'), $code);
            $this->assertSame([3, 4, 3], [self::nodes($html, self::PAGE.'/ul[1]/li'), self::nodes($html, self::PAGE.'/ul[2]/li'), self::nodes($html, self::PAGE.'/ul[3]/li')], $code);
            $this->assertSame([self::HOST], self::texts($html, '//code[@id="onion-address"]'), $code);
            $this->assertSame(['[ '.self::line('public.onion.open').' ]'], self::texts($html, self::PAGE.'/p[@class="acts"]/a'), $code);
            $this->assertSame(4, mb_substr_count(implode(' ', self::texts($html, self::PAGE)), self::CLEAR), $code);
            $this->assertStringNotContainsString(':clear', $html, $code);
            $this->assertSame(['[ onion ]'], self::texts($html, '//footer//a[@href="http://127.0.0.1/onion"]'), $code);
        }
    }
}
