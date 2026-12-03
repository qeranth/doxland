<?php

declare(strict_types=1);

namespace Tests\Feature\Round10;

use App\Http\Middleware\SecurityHeaders;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class FontPolicyTest extends TestCase
{
    use FakesCore;

    private const NONCE = 'AAAAAAAAAAAAAAAAAAAAAA==';

    public function test_page_policies_admit_fonts_only_from_the_site_and_nothing_else_changes(): void
    {
        foreach ([true, false] as $production) {
            $shell = SecurityHeaders::shellPolicy(self::NONCE, $production);
            $this->assertStringContainsString("; style-src 'self'; font-src 'self'; img-src 'self' blob:;", $shell);
            foreach ([[false, false], [true, false], [false, true], [true, true]] as [$worker, $blob]) {
                $plain = SecurityHeaders::htmlPolicy(self::NONCE, $production, $worker, $blob);
                $this->assertSame(1, mb_substr_count($plain, "font-src 'self';"));
                $this->assertStringContainsString("; style-src 'self'; font-src 'self'; img-src 'self'", $plain);
            }
            $this->assertStringNotContainsString('font-src', SecurityHeaders::embedPolicy($production));
        }
        $this->assertStringNotContainsString('font-src', SecurityHeaders::PLAIN_POLICY);
        $this->assertStringNotContainsString('font-src', SecurityHeaders::FEED_POLICY);
        foreach ([SecurityHeaders::shellPolicy(self::NONCE, true), SecurityHeaders::htmlPolicy(self::NONCE, true)] as $policy) {
            $this->assertStringNotContainsString('data:', $policy);
            $this->assertStringNotContainsString('https:', $policy);
            $this->assertStringNotContainsString('*', $policy);
        }
    }

    public function test_pages_and_error_pages_send_the_font_source(): void
    {
        foreach (['/', '/tos', '/login', '/no/such/page'] as $path) {
            $policy = (string) $this->get($path)->headers->get('Content-Security-Policy');
            $this->assertStringContainsString("font-src 'self'", $policy, $path);
        }
        $this->assertStringNotContainsString('font-src', (string) $this->getJson('/j/recent')->headers->get('Content-Security-Policy'));
    }
}
