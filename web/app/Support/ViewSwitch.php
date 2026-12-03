<?php

declare(strict_types=1);

namespace App\Support;

use Closure;

final class ViewSwitch
{
    /**
     * @param  'auto'|'text'|'code'  $display
     * @param  'text'|'code'|null  $as
     * @param  Closure('text'|'code'): string  $url
     * @return list<array{view: 'auto'|'text'|'code', url: string, current: bool}>
     */
    public static function links(string $display, bool $encrypted, ?string $as, string $home, Closure $url): array
    {
        $default = $encrypted ? 'auto' : $display;
        $order = match ($default) {
            'auto' => ['auto', 'text', 'code'],
            'text' => ['text', 'code'],
            'code' => ['code', 'text'],
        };
        $links = [];
        foreach ($order as $view) {
            $links[] = $view === $default || $view === 'auto'
                ? ['view' => $view, 'url' => $home, 'current' => $as === null]
                : ['view' => $view, 'url' => $url($view), 'current' => $as === $view];
        }

        return $links;
    }

    /**
     * @param  'auto'|'text'|'code'  $display
     * @param  'text'|'code'|null  $as
     * @return 'auto'|'text'|'code'
     */
    public static function shown(string $display, bool $encrypted, ?string $as): string
    {
        return $as ?? ($encrypted ? 'auto' : $display);
    }
}
