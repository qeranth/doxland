<?php

declare(strict_types=1);

namespace App\View;

use App\Support\Nav\Envelope;
use App\Support\Nav\Nav;

final class NavEnvelope
{
    public const ROBOTS = ['noindex' => 'noindex', 'noindex, follow' => 'noindex', 'noindex, nofollow' => 'noindex, nofollow'];

    /**
     * @param  array{title: string, description: ?string, image: string}|null  $og
     * @param  list<string>  $modules
     */
    public static function render(
        Shell $shell,
        int $status,
        string $path,
        string $title,
        string $lang,
        string $dir,
        ?string $robots,
        ?string $canonical,
        ?array $og,
        array $modules,
        string $class,
        ?string $tabs,
        ?string $focus,
        string $main,
    ): ?string {
        if (! in_array($status, Nav::STATUSES, true) || $shell->assets === null || mb_strlen($main) > Envelope::MAX_MAIN_BYTES) {
            return null;
        }

        return Envelope::encode([
            'v' => Nav::VERSION,
            'status' => $status,
            'url' => preg_match(Envelope::PATH, $path) === 1 ? $path : '/',
            'title' => self::clip($title) ?? 'doxland',
            'lang' => $lang,
            'dir' => $dir === 'rtl' ? 'rtl' : 'ltr',
            'head' => [
                'robots' => $robots === null ? null : (self::ROBOTS[$robots] ?? 'noindex, nofollow'),
                'canonical' => $canonical,
                'og' => $og === null || self::clip($og['title']) === null ? null : [
                    'title' => self::clip($og['title']),
                    'description' => self::clip($og['description']),
                    'image' => $og['image'],
                ],
            ],
            'shell' => $shell->envelope(),
            'page' => [
                'modules' => $modules,
                'class' => $class,
                'tabs' => $tabs,
                'focus' => $focus,
            ],
            'main' => $main,
        ]);
    }

    public static function plain(string $escaped): string
    {
        return trim(html_entity_decode($escaped, ENT_QUOTES | ENT_HTML5, 'UTF-8'));
    }

    private static function clip(?string $value): ?string
    {
        $value = trim(preg_replace('/\s+/u', ' ', $value ?? '') ?? '');

        return $value === '' ? null : mb_substr($value, 0, Envelope::MAX_TITLE);
    }
}
