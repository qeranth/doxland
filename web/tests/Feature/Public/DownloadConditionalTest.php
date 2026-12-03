<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use Illuminate\Support\Facades\Http;
use Illuminate\Testing\TestResponse;
use Symfony\Component\HttpFoundation\Response;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class DownloadConditionalTest extends TestCase
{
    use FakesCore;

    private const ID = 'Ab3dE5gH9jK1';

    private const ETAG = 'q0PB4T8Gv6v1aZ-_x9T2bQ';

    private const BODY = "0123456789abcdef\n";

    protected function setUp(): void
    {
        parent::setUp();
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste(), 'content' => self::BODY, 'etag' => self::ETAG]));
    }

    /**
     * @param  array<string, string>  $headers
     * @return TestResponse<Response>
     */
    private function download(array $headers = []): TestResponse
    {
        $response = $this->withHeaders($headers)->get('/p/'.self::ID.'/download');
        $this->flushHeaders();

        return $response;
    }

    public function test_cacheable_downloads_carry_validators_and_revalidate(): void
    {
        $response = $this->download()->assertOk();
        $this->assertSame(self::BODY, $response->getContent());
        $response->assertHeader('ETag', '"'.self::ETAG.'"');
        $response->assertHeader('Last-Modified', 'Sat, 31 Oct 2026 09:00:00 GMT');
        $response->assertHeader('Cache-Control', 'max-age=0, must-revalidate, private');
        $response->assertHeader('Accept-Ranges', 'bytes');
        $response->assertHeader('Content-Security-Policy', "sandbox; default-src 'none'; frame-ancestors 'none'");
    }

    public function test_anonymous_downloads_start_no_session_and_set_no_cookie(): void
    {
        foreach ([[], ['If-None-Match' => '"'.self::ETAG.'"'], ['Range' => 'bytes=0-3']] as $headers) {
            $response = $this->download($headers);
            $this->assertContains($response->getStatusCode(), [200, 206, 304]);
            $this->assertSame([], $response->headers->getCookies(), json_encode($headers, JSON_THROW_ON_ERROR));
        }
    }

    public function test_matching_entity_tags_answer_not_modified(): void
    {
        foreach (['"'.self::ETAG.'"', 'W/"'.self::ETAG.'"', '"other", "'.self::ETAG.'"', '*', ' "x" ,W/"'.self::ETAG.'" '] as $header) {
            $response = $this->download(['If-None-Match' => $header])->assertStatus(304);
            $this->assertSame('', $response->getContent(), $header);
            $response->assertHeader('ETag', '"'.self::ETAG.'"');
            $response->assertHeader('Last-Modified', 'Sat, 31 Oct 2026 09:00:00 GMT');
            $response->assertHeader('X-Content-Type-Options', 'nosniff');
        }
        foreach (['"other"', 'W/"nope"', self::ETAG, '"'.self::ETAG, str_repeat('"a",', 17).'"'.self::ETAG.'"', '"'.str_repeat('a', 1100).'"'] as $header) {
            $this->download(['If-None-Match' => $header])->assertOk();
        }
    }

    public function test_if_modified_since_is_used_only_without_if_none_match_and_only_for_imf_dates(): void
    {
        $this->download(['If-Modified-Since' => 'Sat, 31 Oct 2026 09:00:00 GMT'])->assertStatus(304);
        $this->download(['If-Modified-Since' => 'Sun, 01 Nov 2026 09:00:00 GMT'])->assertStatus(304);
        $this->download(['If-Modified-Since' => 'Sat, 31 Oct 2026 08:59:59 GMT'])->assertOk();
        $this->download(['If-Modified-Since' => 'Saturday, 31-Oct-26 09:00:00 GMT'])->assertOk();
        $this->download(['If-Modified-Since' => 'Sat Oct 31 09:00:00 2026'])->assertOk();
        $this->download(['If-Modified-Since' => 'Tue, 31 Feb 2026 09:00:00 GMT'])->assertOk();
        $this->download(['If-Modified-Since' => 'Sun, 01 Nov 2026 09:00:00 GMT', 'If-None-Match' => '"other"'])->assertOk();
    }

    public function test_single_ranges_answer_partial_content(): void
    {
        $cases = ['bytes=0-3' => ['0123', '0-3'], 'bytes=10-' => ["abcdef\n", '10-16'], 'bytes=-4' => ["def\n", '13-16'], 'bytes=5-500' => ["56789abcdef\n", '5-16'], 'bytes=-100' => [self::BODY, '0-16']];
        foreach ($cases as $range => [$body, $span]) {
            $response = $this->download(['Range' => $range])->assertStatus(206);
            $this->assertSame($body, $response->getContent(), $range);
            $response->assertHeader('Content-Range', 'bytes '.$span.'/17');
            $response->assertHeader('ETag', '"'.self::ETAG.'"');
        }
    }

    public function test_unsatisfiable_ranges_answer_416_and_malformed_ones_are_ignored(): void
    {
        foreach (['bytes=17-', 'bytes=99-100', 'bytes=-0'] as $range) {
            $response = $this->download(['Range' => $range])->assertStatus(416);
            $response->assertHeader('Content-Range', 'bytes */17');
            $this->assertSame('', $response->getContent());
        }
        foreach (['bytes=0-1,3-4', 'items=0-1', 'bytes=5-2', 'bytes=-', 'bytes=1234567890123456-', 'bytes=0-'.str_repeat('1', 130), 'bytes = 0-1'] as $range) {
            $this->assertSame(self::BODY, $this->download(['Range' => $range])->assertOk()->getContent(), $range);
        }
    }

    public function test_if_range_needs_the_exact_strong_tag(): void
    {
        $this->download(['Range' => 'bytes=0-0', 'If-Range' => '"'.self::ETAG.'"'])->assertStatus(206);
        $this->download(['Range' => 'bytes=0-0', 'If-Range' => 'W/"'.self::ETAG.'"'])->assertOk();
        $this->download(['Range' => 'bytes=0-0', 'If-Range' => '"stale"'])->assertOk();
        $this->download(['Range' => 'bytes=0-0', 'If-Range' => 'Sat, 31 Oct 2026 09:00:00 GMT'])->assertOk();
    }

    public function test_non_cacheable_downloads_ignore_every_precondition(): void
    {
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste(['has_password' => true]), 'content' => self::BODY, 'etag' => null]));
        $response = $this->download(['If-None-Match' => '*', 'Range' => 'bytes=0-1', 'If-Modified-Since' => 'Sun, 01 Nov 2026 09:00:00 GMT'])->assertOk();
        $this->assertSame(self::BODY, $response->getContent());
        $response->assertHeader('Cache-Control', 'no-store, private');
        $response->assertHeader('Accept-Ranges', 'none');
    }

    public function test_a_malformed_or_missing_etag_member_fails_closed(): void
    {
        foreach (['"quoted"', 'short', 7] as $etag) {
            $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste(), 'content' => self::BODY, 'etag' => $etag]));
            $this->download()->assertStatus(503);
        }
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste(), 'content' => self::BODY]));
        $this->download()->assertStatus(503);
    }
}
