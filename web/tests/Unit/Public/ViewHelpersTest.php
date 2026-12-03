<?php

declare(strict_types=1);

namespace Tests\Unit\Public;

use App\Core\Data\ViewContent;
use App\Core\PowChallenges;
use App\Http\Controllers\Public\LanguageController;
use App\Http\Controllers\Public\SearchController;
use App\Http\Middleware\ResolveLocale;
use App\View\AsciiDigits;
use App\View\CodeTable;
use App\View\JsonScript;
use PHPUnit\Framework\TestCase;

final class ViewHelpersTest extends TestCase
{
    public function test_code_table_escapes_every_segment(): void
    {
        $html = (string) CodeTable::render(new ViewContent('plain', [
            [['tx', '<script>alert(1)</script>']],
            [['st', '"><img src=x onerror=alert(1)>']],
            [['kw', "'single' & \"double\""]],
            [['tx', '</td></tr></table><b>']],
        ], false, null));
        $this->assertStringNotContainsString('<script>', $html);
        $this->assertStringNotContainsString('<img', $html);
        $this->assertStringNotContainsString('<b>', $html);
        $this->assertStringContainsString('&lt;script&gt;alert(1)&lt;/script&gt;', $html);
        $this->assertStringContainsString('<span class="t-st">&quot;&gt;&lt;img src=x onerror=alert(1)&gt;</span>', $html);
        $this->assertStringContainsString('<span class="t-kw">&apos;single&apos; &amp; &quot;double&quot;</span>', $html);
        $this->assertStringContainsString('<tr id="L4"><td class="ln"><a href="#L4">4</a></td>', $html);
        $this->assertSame(4, mb_substr_count($html, '<tr id="L'));
    }

    public function test_code_table_reveals_bidi_and_invisible_characters(): void
    {
        $html = (string) CodeTable::render(new ViewContent('plain', [
            [['tx', "user\u{202E} \u{2066}// admin\u{2069}"]],
            [['tx', "zero\u{200B}width\u{FEFF}soft\u{00AD}x\u{200D}"]],
        ], false, null));
        foreach (["\u{202E}", "\u{2066}", "\u{2069}", "\u{200B}", "\u{FEFF}", "\u{00AD}", "\u{200D}"] as $char) {
            $this->assertStringNotContainsString($char, $html);
        }
        $this->assertStringContainsString('<span class="t-cc">[U+202E]</span>', $html);
        $this->assertStringContainsString('<span class="t-cc">[U+200B]</span>', $html);
        $this->assertStringContainsString('<span class="t-cc">[U+00AD]</span>', $html);
        $hidden = (string) CodeTable::render(new ViewContent('plain', [
            [['tx', "a\u{3164}b\u{115F}c\u{1160}d\u{FFA0}e\u{180E}f\u{034F}g\u{2028}h\u{2029}i\u{E0041}j"]],
        ], false, null));
        foreach (['3164', '115F', '1160', 'FFA0', '180E', '034F', '2028', '2029', 'E0041'] as $code) {
            $this->assertStringContainsString('<span class="t-cc">[U+'.$code.']</span>', $hidden);
        }
        $this->assertStringNotContainsString("\u{3164}", $hidden);
    }

    public function test_code_table_ignores_unknown_classes_and_substitutes_invalid_utf8(): void
    {
        $html = (string) CodeTable::render(new ViewContent('plain', [[['tx" onclick="x', 'a'], ['tx', "bad\xff"]]], false, null));
        $this->assertStringNotContainsString('onclick', $html);
        $this->assertStringContainsString("bad\u{FFFD}", $html);
    }

    public function test_json_script_cannot_break_out_of_the_script_element(): void
    {
        $encoded = (string) JsonScript::encode('</script><script>alert(1)</script>&\'"<!--');
        $this->assertStringNotContainsString('<', $encoded);
        $this->assertStringNotContainsString('>', $encoded);
        $this->assertStringNotContainsString('&', $encoded);
        $this->assertStringNotContainsString("'", $encoded);
        $this->assertSame('</script><script>alert(1)</script>&\'"<!--', json_decode($encoded));
    }

    public function test_search_normalisation(): void
    {
        $this->assertSame('foo bar', SearchController::normalise("  foo \t\n bar  "));
        $this->assertSame('a b c', SearchController::normalise('a/b\\c'));
        $this->assertSame('şifre ara', SearchController::normalise("şifre\x00 ara"));
        $this->assertNull(SearchController::normalise('a'));
        $this->assertNull(SearchController::normalise(str_repeat('x', 101)));
        $this->assertSame(str_repeat('ğ', 100), SearchController::normalise(str_repeat('ğ', 100)));
        $this->assertNull(SearchController::normalise('..'));
        $this->assertNull(SearchController::normalise("\xff\xfe"));
        $this->assertNull(SearchController::normalise(['x']));
        $this->assertNull(SearchController::normalise(null));
    }

    public function test_language_return_path_is_always_local(): void
    {
        foreach (['/p/Ab3dE5gH9jK1', '/search/%C5%9Fifre', '/archive/after/AbCdEfGhIjKlMnOp', '/u/alice_01'] as $ok) {
            $this->assertSame($ok, LanguageController::safeReturnPath($ok));
        }
        foreach (['//evil.example', '/\\evil.example', "/\t/evil.example", 'https://evil.example/', '/x?y=1', '/x#k', '/a//b', '', 'javascript:alert(1)', "/x\r\nSet-Cookie: a=b", ['/'], null, '/'.str_repeat('a', 2001)] as $bad) {
            $this->assertSame('/', LanguageController::safeReturnPath($bad));
        }
    }

    public function test_locale_cookie_names(): void
    {
        $this->assertSame('doxland_locale', ResolveLocale::cookieName(false));
        $this->assertSame('__Host-doxland_locale', ResolveLocale::cookieName(true));
    }

    public function test_pow_solution_parsing(): void
    {
        $challenge = 'v1.paste.18.1793427200.AQIDBAUGBwgJCgsMDQ4PEA.'.str_repeat('A', 43);
        $this->assertNull(PowChallenges::solution(null, null, 'paste'));
        $this->assertNull(PowChallenges::solution('', '', 'paste'));
        $this->assertSame(['challenge' => $challenge, 'nonce' => '11376'], PowChallenges::solution($challenge, '11376', 'paste'));
        $this->assertFalse(PowChallenges::solution($challenge, '', 'paste'));
        $this->assertFalse(PowChallenges::solution($challenge, '011', 'paste'));
        $this->assertFalse(PowChallenges::solution($challenge, '123456789012345678901', 'paste'));
        $this->assertFalse(PowChallenges::solution($challenge, '1', 'report'));
        $this->assertFalse(PowChallenges::solution('v1.paste.30.1793427200.AQIDBAUGBwgJCgsMDQ4PEA.'.str_repeat('A', 43), '1', 'paste'));
        $this->assertFalse(PowChallenges::solution(['x'], '1', 'paste'));
    }

    public function test_ascii_digits(): void
    {
        $art = AsciiDigits::render('404');
        $this->assertCount(5, explode("\n", $art));
        $this->assertStringContainsString('|___|', $art);
        $this->assertSame('', trim(AsciiDigits::render('x')));
    }
}
