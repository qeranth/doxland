<?php

declare(strict_types=1);

namespace Tests\Unit\Support;

use App\Support\Nav\Envelope;
use App\Support\Nav\Nav;
use App\Support\PageId;
use InvalidArgumentException;
use PHPUnit\Framework\TestCase;

final class NavEnvelopeTest extends TestCase
{
    /** @return array<string, mixed> */
    private static function valid(): array
    {
        return [
            'v' => 1,
            'status' => 200,
            'url' => '/browse',
            'title' => 'browse - doxland',
            'lang' => 'en',
            'dir' => 'ltr',
            'head' => ['robots' => null, 'canonical' => null, 'og' => null],
            'shell' => ['head' => 'compact', 'section' => 'browse', 'account' => null, 'session' => 'guest', 'role' => 'guest', 'rank' => null,
                'unread' => 0, 'crew' => null, 'theme' => 'classic', 'assets' => str_repeat('a', 64)],
            'page' => ['modules' => [], 'class' => 'public', 'tabs' => 'browse', 'focus' => null],
            'main' => '<div class="page"></div>',
        ];
    }

    /**
     * @param  array<string, mixed>  $base
     * @return array<string, mixed>
     */
    private static function set(array $base, string $path, mixed $value): array
    {
        $parts = explode('.', $path, 2);
        if (count($parts) === 1) {
            $base[$parts[0]] = $value;

            return $base;
        }
        $inner = $base[$parts[0]];
        self::assertIsArray($inner);
        $inner[$parts[1]] = $value;
        $base[$parts[0]] = $inner;

        return $base;
    }

    public function test_a_valid_envelope_encodes_in_member_order_and_parses_back(): void
    {
        $json = Envelope::encode(self::valid());
        $this->assertStringStartsWith('{"v":1,"status":200,"url":"/browse","title":', $json);
        $this->assertSame(self::valid(), Envelope::parse($json));
        $this->assertSame('<div class="page"></div>', Envelope::main($json));
        $mapped = Envelope::mapMain($json, static fn (string $main): string => $main.'<p>x</p>');
        $this->assertSame('<div class="page"></div><p>x</p>', Envelope::main((string) $mapped));
        $with = Envelope::with(self::valid(), ['status' => 404, 'url' => '/x', 'class' => 'protected']);
        $parsed = Envelope::parse($with);
        $this->assertIsArray($parsed);
        $this->assertSame(404, $parsed['status']);
        $page = $parsed['page'];
        $this->assertIsArray($page);
        $this->assertSame('protected', $page['class']);
        $og = Envelope::parse(Envelope::encode(self::set(self::valid(), 'head.og', ['title' => 'paste', 'description' => null, 'image' => 'https://doxland.test/og/x.png'])));
        $this->assertNotNull($og);
    }

    public function test_every_missing_extra_mistyped_or_oversized_member_is_refused(): void
    {
        $valid = self::valid();
        $cases = [
            'v' => 2, 'status' => 500, 'url' => 'browse', 'title' => '', 'lang' => 'english', 'dir' => 'up', 'head.robots' => 'index',
            'head.canonical' => 'javascript:alert(1)', 'head.og' => ['title' => 'x'], 'shell.head' => 'tall', 'shell.section' => 'home',
            'shell.account' => 'admin', 'shell.session' => 'short', 'shell.role' => 'root', 'shell.rank' => 'gold', 'shell.unread' => -1,
            'shell.crew' => 'TOOLONG', 'shell.theme' => 'A', 'shell.assets' => 'xyz', 'page.modules' => ['a', 'b', 'c', 'd'], 'page.class' => 'open',
            'page.tabs' => 'Bad Tabs', 'page.focus' => '1x', 'main' => 7,
        ];
        foreach ($cases as $path => $value) {
            $broken = self::set($valid, $path, $value);
            $this->assertNull(Envelope::check($broken), $path);
            try {
                Envelope::encode($broken);
                $this->fail('encoded '.$path);
            } catch (InvalidArgumentException) {
                $this->addToAssertionCount(1);
            }
        }
        $this->assertNull(Envelope::check(['main' => ''] + $valid));
        $this->assertNull(Envelope::check($valid + ['extra' => 1]));
        $missing = $valid;
        unset($missing['title']);
        $this->assertNull(Envelope::check($missing));
        $this->assertNull(Envelope::check(self::set($valid, 'shell.unread', Envelope::MAX_UNREAD + 1)));
        $this->assertNotNull(Envelope::check(self::set($valid, 'shell.unread', Envelope::MAX_UNREAD)));
        $this->assertNull(Envelope::check(self::set($valid, 'url', '/'.str_repeat('a', Envelope::MAX_URL))));
        $this->assertNotNull(Envelope::check(self::set($valid, 'url', '/'.str_repeat('a', Envelope::MAX_URL - 1))));
        $this->assertNull(Envelope::check(self::set($valid, 'url', '/a?b')));
        $this->assertNull(Envelope::check(self::set($valid, 'url', '/a#k2=x')));
        $this->assertNull(Envelope::check(self::set($valid, 'url', '//other.test/x')));
        $this->assertNull(Envelope::check(self::set($valid, 'url', '/\\other.test/x')));
        $this->assertNotNull(Envelope::check(self::set($valid, 'url', '/')));
        $this->assertNull(Envelope::check(self::set($valid, 'main', str_repeat('m', Envelope::MAX_MAIN_BYTES + 1))));
        $this->assertNotNull(Envelope::check(self::set($valid, 'main', str_repeat('m', Envelope::MAX_MAIN_BYTES))));
        $this->assertNull(Envelope::check(self::set($valid, 'page.modules', ['paste-view', 'paste-view'])));
        $this->assertNull(Envelope::check(self::set($valid, 'title', str_repeat('t', Envelope::MAX_TITLE + 1))));
        $reordered = ['status' => 200, 'v' => 1] + $valid;
        $this->assertNull(Envelope::check($reordered));
        foreach (['', '[]', '{', 'null', '{"v":1}', ' {"v":1}', str_repeat(' ', Envelope::MAX_BYTES + 1)] as $raw) {
            $this->assertNull(Envelope::parse($raw), $raw);
        }
    }

    public function test_the_session_digest_follows_browser_17_8(): void
    {
        $marker = rtrim(strtr(base64_encode(str_repeat("\x01", 32)), '+/', '-_'), '=');
        $expected = rtrim(strtr(base64_encode(mb_substr(hash('sha256', "doxland-nav-session-v1\0".str_repeat("\x01", 32), true), 0, 16, '8bit')), '+/', '-_'), '=');
        $this->assertSame($expected, Nav::digest($marker));
        $this->assertSame(22, mb_strlen(Nav::digest($marker)));
        foreach (['', 'short', str_repeat('A', 44), str_repeat('*', 43)] as $bad) {
            try {
                Nav::digest($bad);
                $this->fail('a malformed marker was digested');
            } catch (InvalidArgumentException) {
                $this->addToAssertionCount(1);
            }
        }
    }

    public function test_classes_only_rise_and_sections_follow_the_routes(): void
    {
        $this->assertSame('secret', Nav::higher('secret', 'public'));
        $this->assertSame('protected', Nav::higher('private', 'protected'));
        $this->assertSame('new', Nav::section('paste.new'));
        $this->assertSame('browse', Nav::section('today.day'));
        $this->assertSame('search', Nav::section('search.results.after'));
        $this->assertNull(Nav::section('user.show'));
        $this->assertSame('inbox', Nav::account('inbox.after'));
        $this->assertSame('me', Nav::account('account.friends'));
        $this->assertSame('login', Nav::account('login.2fa'));
        $this->assertNull(Nav::account('friends'));
        try {
            Nav::higher('open', 'public');
            $this->fail('an unknown class was accepted');
        } catch (InvalidArgumentException) {
            $this->addToAssertionCount(1);
        }
    }

    public function test_page_ids_carry_the_prefetch_suffix_only_for_prefetches(): void
    {
        $page = new PageId;
        $this->assertMatchesRegularExpression(PageId::PATTERN, $page->start());
        $this->assertFalse($page->prefetch());
        $id = $page->start(true);
        $this->assertMatchesRegularExpression('/\A[A-Za-z0-9_-]{22}\.p\z/', $id);
        $this->assertTrue($page->prefetch());
        $page->stop();
        $this->assertNull($page->value());
        $this->assertFalse($page->prefetch());
        foreach (['x', str_repeat('a', 22).'.q', str_repeat('a', 22).'.p.p', str_repeat('a', 23)] as $bad) {
            $this->assertDoesNotMatchRegularExpression(PageId::PATTERN, $bad);
        }
    }
}
