<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\Core\CoreFailure;
use App\View\AsciiDigits;
use App\View\Composers\ErrorComposer;
use App\View\ErrorArt;
use Illuminate\Support\Facades\Http;
use PHPUnit\Framework\Attributes\DataProvider;
use RuntimeException;
use Symfony\Component\HttpKernel\Exception\HttpException;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class ErrorPageTest extends TestCase
{
    use FakesCore;

    private const NOW = 1_793_427_200;

    #[DataProvider('retryAfterValues')]
    public function test_retry_after_is_parsed_and_bounded(mixed $header, ?int $expected): void
    {
        $this->assertSame($expected, ErrorComposer::parseRetryAfter($header, self::NOW));
    }

    /** @return iterable<string, array{mixed, ?int}> */
    public static function retryAfterValues(): iterable
    {
        yield 'seconds' => ['42', 42];
        yield 'padded seconds' => [' 42 ', 42];
        yield 'zero' => ['0', 0];
        yield 'integer' => [30, 30];
        yield 'negative integer' => [-1, null];
        yield 'over a day is capped' => ['999999', ErrorComposer::MAX_RETRY_AFTER];
        yield 'absurd digit string is capped' => [str_repeat('9', 30), ErrorComposer::MAX_RETRY_AFTER];
        yield 'header too long' => [str_repeat('9', 65), null];
        yield 'http date in the future' => [gmdate('D, d M Y H:i:s', self::NOW + 90).' GMT', 90];
        yield 'http date in the past' => [gmdate('D, d M Y H:i:s', self::NOW - 90).' GMT', 0];
        yield 'http date with a wrong weekday' => ['Mon, 31 Oct 2026 09:00:00 GMT', null];
        yield 'other date format' => ['2026-10-31T09:00:00Z', null];
        yield 'decimal' => ['1.5', null];
        yield 'signed' => ['-5', null];
        yield 'empty' => ['', null];
        yield 'array' => [['5'], null];
        yield 'null' => [null, null];
    }

    public function test_retry_after_comes_from_core_failures_and_header_lists(): void
    {
        $this->assertSame(42, ErrorComposer::retryAfter(CoreFailure::tooManyRequests(42), self::NOW));
        $this->assertSame(7, ErrorComposer::retryAfter(new HttpException(429, 'x', null, ['retry-after' => ['7', '9']]), self::NOW));
        $this->assertNull(ErrorComposer::retryAfter(new HttpException(429), self::NOW));
        $this->assertNull(ErrorComposer::retryAfter(new RuntimeException('x'), self::NOW));
        $this->assertNull(ErrorComposer::retryAfter(null, self::NOW));
    }

    public function test_status_outside_the_error_range_renders_as_500(): void
    {
        $this->assertSame(500, ErrorComposer::status(new RuntimeException('x')));
        $this->assertSame(500, ErrorComposer::status(new HttpException(302)));
        $this->assertSame(500, ErrorComposer::status(new HttpException(600)));
        $this->assertSame(451, ErrorComposer::status(new HttpException(451)));
        $this->assertSame(500, ErrorComposer::status(null));
    }

    public function test_not_found_page_shows_the_figure_the_art_and_the_text(): void
    {
        $html = (string) $this->get('/definitely/not/here')->assertNotFound()->getContent();
        $this->assertStringContainsString('<div class="err-pic" aria-hidden="true">', $html);
        $this->assertStringContainsString('<pre class="err-figure" dir="ltr">'.e(AsciiDigits::render('404')).'</pre>', $html);
        $this->assertStringContainsString('<pre class="err-art" dir="ltr">'.e(ErrorArt::for(404)).'</pre>', $html);
        $this->assertStringContainsString('<h2>page not found</h2>', $html);
        $this->assertStringContainsString('<p>nothing is at this address. it may have been removed, or the link is missing a part.</p>', $html);
        $this->assertStringContainsString('<p class="meta">try one of these:</p>', $html);
        $this->assertStringContainsString('<p class="ways"><a href="http://127.0.0.1">[&nbsp;go to the home page&nbsp;]</a> <a href="http://127.0.0.1/new">[&nbsp;new paste&nbsp;]</a> <a href="http://127.0.0.1/search">[&nbsp;search&nbsp;]</a> </p>', $html);
        $this->assertStringContainsString('<p class="err-code">error 404</p>', $html);
        $this->assertStringContainsString('<meta name="robots" content="noindex, nofollow">', $html);
        $this->assertStringContainsString('<title>page not found - doxland', $html);
        $this->assertStringContainsString('<header class="site-head full">', $html);
    }

    public function test_rate_limit_page_uses_the_core_retry_delay_and_its_own_art(): void
    {
        $this->core('GET /trending', self::coreError(429, 'rate_limited', ['retry_after' => 42]));
        $html = (string) $this->get('/trending')->assertStatus(429)->getContent();
        $this->assertStringContainsString('<h2>slow down a little</h2>', $html);
        $this->assertStringContainsString('try again in 42 seconds.', $html);
        $this->assertStringContainsString(e(ErrorArt::for(429)), $html);
        $this->assertStringContainsString('<p class="ways"><a href="http://127.0.0.1">[&nbsp;go to the home page&nbsp;]</a> </p>', $html);
        $this->assertStringNotContainsString('try one of these', $html);
    }

    public function test_unavailable_page_has_its_own_art_and_turkish_text(): void
    {
        $this->core('GET /trending', Http::failedConnection());
        $html = (string) $this->withHeader('Accept-Language', 'tr')->get('/trending')->assertStatus(503)->getContent();
        $this->assertStringContainsString(e(ErrorArt::for(503)), $html);
        $this->assertStringContainsString('<html lang="tr" dir="ltr" data-theme="classic" ', $html);
        $this->assertStringContainsString('<h2>doxland şu anda meşgul</h2>', $html);
        $this->assertStringContainsString('<a href="http://127.0.0.1/trending">[&nbsp;yeniden dene&nbsp;]</a>', $html);
        $this->assertStringContainsString('<p class="err-code">hata 503</p>', $html);
    }

    public function test_gone_pages_name_the_reason(): void
    {
        $this->core('GET /pastes/Ab3dE5gH9jK1/view', self::coreError(410, 'gone', ['reason' => 'burned']));
        $html = (string) $this->get('/p/Ab3dE5gH9jK1')->assertStatus(410)->getContent();
        $this->assertStringContainsString('this paste could be read once, and it has been read.', $html);
        $this->assertStringContainsString('<h2>this paste is gone</h2>', $html);
        $this->assertStringContainsString('<a href="http://127.0.0.1/browse">[&nbsp;browse&nbsp;]</a>', $html);
        $this->assertStringContainsString(e(ErrorArt::for(410)), $html);
    }

    public function test_error_pages_are_right_to_left_on_arabic_pages_with_ltr_art(): void
    {
        $html = (string) $this->withUnencryptedCookie('doxland_locale', 'ar')->get('/definitely/not/here')->assertNotFound()->getContent();
        $this->assertStringContainsString('<html lang="ar" dir="rtl" data-theme="classic" ', $html);
        $this->assertStringContainsString('<pre class="err-figure" dir="ltr">', $html);
        $this->assertStringContainsString('<pre class="err-art" dir="ltr">', $html);
    }
}
