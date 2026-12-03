<?php

declare(strict_types=1);

namespace App\View;

use App\Support\Integrity\Subresources;
use Illuminate\Foundation\Vite;
use Illuminate\Foundation\ViteException;
use Illuminate\Support\HtmlString;

final class FontPreload
{
    public const ASSET = 'resources/fonts/doxland-mono-latin-400.woff2';

    public static function tag(): HtmlString
    {
        try {
            $url = app(Vite::class)->asset(self::ASSET);
        } catch (ViteException) {
            return new HtmlString('');
        }
        if (! is_string($url) || $url === '') {
            return new HtmlString('');
        }
        $attributes = ['rel' => 'preload', 'href' => $url, 'as' => 'font', 'type' => 'font/woff2'];
        foreach (app(Subresources::class)->attributes($url) as $name => $value) {
            if (is_string($value)) {
                $attributes[$name] = $value;
            }
        }
        $attributes['crossorigin'] = 'anonymous';
        $tag = '<link';
        foreach ($attributes as $name => $value) {
            $tag .= ' '.$name.'="'.e($value).'"';
        }

        return new HtmlString($tag.'>');
    }
}
