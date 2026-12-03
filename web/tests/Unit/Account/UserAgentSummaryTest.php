<?php

declare(strict_types=1);

namespace Tests\Unit\Account;

use App\Auth\UserAgentSummary;
use PHPUnit\Framework\TestCase;

final class UserAgentSummaryTest extends TestCase
{
    public function test_common_browsers_are_summarised(): void
    {
        $cases = [
            'Mozilla/5.0 (X11; Ubuntu; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) HeadlessChrome/156.0.0.0 Safari/537.36' => 'Headless Chrome 156 · Linux',
            'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36 Edg/141.0.0.0' => 'Edge 141 · Windows',
            'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36' => 'Chrome 141 · Windows',
            'Mozilla/5.0 (X11; Linux x86_64; rv:145.0) Gecko/20100101 Firefox/145.0' => 'Firefox 145 · Linux',
            'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/19.1 Safari/605.1.15' => 'Safari 19 · macOS',
            'Mozilla/5.0 (iPhone; CPU iPhone OS 19_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/19.1 Mobile/15E148 Safari/604.1' => 'Safari 19 · iOS',
            'Mozilla/5.0 (Linux; Android 16; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Mobile Safari/537.36' => 'Chrome 141 · Android',
            'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36 OPR/125.0.0.0' => 'Opera 125 · Windows',
            'curl/8.5.0' => 'curl 8',
        ];
        foreach ($cases as $agent => $summary) {
            $this->assertSame($summary, UserAgentSummary::of($agent), $agent);
        }
    }

    public function test_unknown_agents_have_no_summary(): void
    {
        $this->assertNull(UserAgentSummary::of(''));
        $this->assertNull(UserAgentSummary::of('<script>alert(1)</script>'));
        $this->assertNull(UserAgentSummary::of(str_repeat('A', 160)));
    }

    public function test_only_the_matched_version_digits_are_kept(): void
    {
        $this->assertSame('Firefox 1234', UserAgentSummary::of('Firefox/1234567<b>x</b>'));
    }
}
