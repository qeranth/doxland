<?php

declare(strict_types=1);

namespace Tests\Feature\Security;

use Illuminate\Support\Facades\Http;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\Support\ReadsViews;
use Tests\TestCase;

final class Round4HardeningTest extends TestCase
{
    use FakesCore;
    use ReadsViews;

    private const ID = 'Ab3dE5gH9jK1';

    /**
     * @param  array<array-key, mixed>  $document
     * @param  array<string, mixed>  $paste
     */
    private function serve(array $document, array $paste = []): void
    {
        $this->core('GET /pastes/'.self::ID.'/view', Http::response([
            'paste' => self::paste($paste + ['display' => 'auto', 'syntax' => 'text']),
            'viewer' => self::viewer(),
            'content' => self::documentContent($document),
        ]));
        $this->core('GET /pastes/'.self::ID.'/comments', Http::response(['items' => [], 'next' => null]));
    }

    public function test_model_strings_reach_the_page_only_escaped(): void
    {
        $text = "<script>alert(1)</script> see https://example.org/a\n\na,b\n<img src=x>,2\n";
        $document = self::patched(self::textDocument($text, ['kind' => 'mixed']), 'blocks', [
            ['type' => 'paragraph', 'from' => 1, 'to' => 1, 'dir' => 'ltr', 'lang' => 'en', 'reflow' => false, 'joins' => [], 'lines' => [[
                ['t', '<script>alert(1)</script> see '],
                ['l', 'https://example.org/a', 'https://example.org/a', '"><svg onload=alert(2)>'],
            ]]],
            ['type' => 'data', 'from' => 3, 'to' => 4, 'format' => 'csv', 'valid' => true, 'error' => null, 'highlighted' => false, 'lines' => [],
                'table' => ['delimiter' => ',', 'header' => true, 'columns' => 2, 'rows' => 1, 'head' => ['a', 'b'], 'body' => [['<img src=x>', '2']], 'truncated' => false]],
        ]);
        $this->serve($document, ['size_bytes' => 72, 'line_count' => 4]);
        $html = (string) $this->get('/p/'.self::ID)->assertOk()->getContent();
        $body = mb_substr($html, (int) mb_strpos($html, '<main'));
        $this->assertStringNotContainsString('<script>alert(1)', $body);
        $this->assertStringNotContainsString('<svg', $body);
        $this->assertStringNotContainsString('<img', $body);
        $this->assertStringContainsString('&lt;script&gt;alert(1)&lt;/script&gt;', $body);
        $this->assertStringContainsString('&lt;img src=x&gt;', $body);
        $this->assertMatchesRegularExpression('#<a href="https://example\.org/a" rel="nofollow ugc noopener noreferrer">&quot;&gt;&lt;svg onload=alert\(2\)&gt;</a>#', $body);
        $this->assertStringNotContainsString('target=', $body);
    }

    public function test_dangerous_hrefs_never_become_links(): void
    {
        foreach (['javascript:alert(1)', 'data:text/html;base64,PHNjcmlwdD4=', 'vbscript:x', '//evil.example', "https://example.org/'onmouseover='x"] as $href) {
            $document = self::patched(self::textDocument("click me\n"), 'blocks.0.lines.0', [['l', 'click me', $href, 'click me']]);
            $this->serve($document, ['size_bytes' => 9]);
            $response = $this->get('/p/'.self::ID)->assertOk();
            $body = (string) $response->getContent();
            $this->assertStringNotContainsString('href="'.htmlspecialchars($href, ENT_QUOTES), $body, $href);
            $this->assertStringNotContainsString('javascript:', $body, $href);
            $this->assertStringNotContainsString('vbscript:', $body, $href);
        }
    }

    public function test_markers_are_never_passed_through_as_text(): void
    {
        $document = self::patched(self::textDocument("ab\n"), 'blocks.0.lines.0', [['t', "a\u{202E}b"]]);
        $this->serve($document, ['size_bytes' => 3]);
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste(), 'content' => "a\u{202E}b\n", 'etag' => null]));
        $response = $this->get('/p/'.self::ID)->assertOk();
        $response->assertViewHas('document', null);
        $this->assertNotNull($response->viewData('fallback'));
    }

    public function test_a_document_for_an_encrypted_paste_is_never_rendered(): void
    {
        $this->serve(self::textDocument("plaintext leak\n"), ['encrypted' => true, 'display' => 'auto', 'syntax' => 'text']);
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste(['encrypted' => true, 'syntax' => 'text']), 'content' => 'RFhFMgIBAQ', 'etag' => null]));
        $response = $this->get('/p/'.self::ID)->assertOk();
        $response->assertViewHas('document', null);
        $response->assertViewHas('fallback', null);
        $response->assertViewHas('copyText', null);
        $this->assertStringNotContainsString('plaintext leak', (string) $response->getContent());
        $this->assertSame('"RFhFMgIBAQ"', $this->viewText($response, 'envelope'));
    }

    public function test_an_encrypted_paste_with_a_kind_is_refused(): void
    {
        $this->core('GET /pastes/'.self::ID.'/view', Http::response([
            'paste' => self::paste(['encrypted' => true, 'syntax' => 'text', 'kind' => 'text', 'lang' => 'en', 'dir' => 'ltr']),
            'viewer' => self::viewer(),
            'content' => ['mode' => 'encrypted', 'envelope' => 'RFhFMgIBAQ'],
        ]));
        $this->get('/p/'.self::ID)->assertStatus(503);
    }

    public function test_the_code_view_cookie_grants_nothing(): void
    {
        $this->core('GET /pastes/'.self::ID.'/view', self::coreError(409, 'burn_confirmation_required', ['paste' => self::paste(['burn_after_read' => true, 'comments_enabled' => false])]));
        foreach (['w1n1', 'w0n0', 'admin', "w1n1\r\nSet-Cookie: x=1"] as $value) {
            $this->unencryptedCookies = [];
            $response = $this->withUnencryptedCookie('doxland_code', $value)->get('/p/'.self::ID.'/as/code')->assertOk()->assertViewIs('paste.burn');
            $this->assertNull($response->headers->get('X-Set-Cookie'));
        }
        foreach ($this->coreRequests('GET /pastes/'.self::ID.'/view') as $request) {
            $this->assertStringEndsWith('/view?as=code', $request->url());
            $this->assertFalse($request->hasHeader('Cookie'));
        }
    }
}
