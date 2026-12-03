<?php

declare(strict_types=1);

namespace App\Auth;

final class UserAgentSummary
{
    private const BROWSERS = [
        'Edge' => '#\bEdg(?:e|A|iOS)?/(\d{1,4})#',
        'Opera' => '#\b(?:OPR|Opera)/(\d{1,4})#',
        'Firefox' => '#\b(?:Firefox|FxiOS)/(\d{1,4})#',
        'Headless Chrome' => '#\bHeadlessChrome/(\d{1,4})#',
        'Chrome' => '#\b(?:Chrome|Chromium|CriOS)/(\d{1,4})#',
        'Safari' => '#\bVersion/(\d{1,4})[^ ]* (?:Mobile/[^ ]+ )?Safari/#',
        'curl' => '#\Acurl/(\d{1,4})#',
        'doxland cli' => '#\Adoxland-cli/(\d{1,4})#',
    ];

    private const SYSTEMS = [
        'Android' => '#\bAndroid\b#',
        'iOS' => '#\b(?:iPhone|iPad|iPod)\b#',
        'ChromeOS' => '#\bCrOS\b#',
        'Windows' => '#\bWindows\b#',
        'macOS' => '#\bMac OS X\b#',
        'Linux' => '#\bLinux\b#',
    ];

    public static function of(string $agent): ?string
    {
        $browser = null;
        foreach (self::BROWSERS as $name => $pattern) {
            if (preg_match($pattern, $agent, $match) === 1) {
                $browser = $name.' '.$match[1];
                break;
            }
        }
        $system = null;
        foreach (self::SYSTEMS as $name => $pattern) {
            if (preg_match($pattern, $agent) === 1) {
                $system = $name;
                break;
            }
        }

        return match (true) {
            $browser !== null && $system !== null => $browser.' · '.$system,
            $browser !== null => $browser,
            $system !== null => $system,
            default => null,
        };
    }
}
