<?php

declare(strict_types=1);

namespace App\View;

use Illuminate\Support\HtmlString;

final class ScrollBox
{
    public static function attrs(): HtmlString
    {
        return new HtmlString(' data-scroll-box tabindex="0" role="region" aria-label="'.e(Text::get('common.scroll.label')).'" data-cue="'.e(Text::get('common.scroll.cue')).'"');
    }
}
