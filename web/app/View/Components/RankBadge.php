<?php

declare(strict_types=1);

namespace App\View\Components;

use App\View\Text;
use Illuminate\Support\HtmlString;
use Illuminate\View\Component;

final class RankBadge extends Component
{
    public const RANKS = ['rich', 'elite'];

    public readonly ?string $rank;

    public function __construct(mixed $rank = null)
    {
        $this->rank = self::known($rank);
    }

    public static function known(mixed $rank): ?string
    {
        return is_string($rank) && in_array($rank, self::RANKS, true) ? $rank : null;
    }

    public static function html(mixed $rank): HtmlString
    {
        $span = self::span($rank);

        return new HtmlString($span->toHtml() === '' ? '' : ' '.$span->toHtml());
    }

    public static function span(mixed $rank): HtmlString
    {
        $known = self::known($rank);
        if ($known === null) {
            return new HtmlString('');
        }

        return new HtmlString('<span class="rank rank-'.$known.'" title="'.e(Text::get('common.ranks.title.'.$known)).'">['.e(Text::get('common.ranks.badge.'.$known)).']</span>');
    }

    public function shouldRender(): bool
    {
        return $this->rank !== null;
    }

    public function render(): HtmlString
    {
        return self::html($this->rank);
    }
}
