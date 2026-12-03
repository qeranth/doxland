<?php

declare(strict_types=1);

namespace App\View\Components;

use App\View\NameBudget;
use App\View\NameRef;
use App\View\Text;
use Illuminate\Support\HtmlString;
use Illuminate\View\Component;

final class Name extends Component
{
    public const CONTEXTS = ['meta', 'list', 'profile', 'inbox', 'dm', 'admin'];

    private const SPACE = '&nbsp;';

    public readonly ?NameRef $ref;

    public readonly string $context;

    public function __construct(mixed $user = null, mixed $name = null, mixed $rank = null, mixed $context = 'meta', public readonly bool $link = true)
    {
        $this->ref = NameRef::from($user, $name, $rank);
        $this->context = is_string($context) && in_array($context, self::CONTEXTS, true) ? $context : 'meta';
    }

    public function shouldRender(): bool
    {
        return $this->ref !== null;
    }

    public function render(): HtmlString
    {
        return $this->ref === null ? new HtmlString('') : self::html($this->ref, $this->context, $this->link);
    }

    public static function html(NameRef $ref, string $context = 'meta', bool $link = true): HtmlString
    {
        $plain = $context === 'admin';
        $classes = ['nm'];
        if ($ref->staff() && ! $plain) {
            $classes[] = 'nm-staff';
        } elseif (! $plain) {
            $colour = $ref->colourClass();
            if ($colour !== null) {
                array_push($classes, 'nm-col', $colour);
            } elseif ($ref->effect !== null && $ref->rank !== null) {
                $classes[] = 'nm-r-'.$ref->rank;
            }
            if ($ref->effect !== null) {
                $classes[] = 'nm-fx-'.$ref->effect;
                if ($ref->animated() && ! NameBudget::spend()) {
                    $classes[] = 'nm-still';
                }
            }
        }
        $name = e($ref->username);
        $open = $link
            ? '<a class="'.implode(' ', $classes).'" href="'.e(route($plain ? 'admin.users.show' : 'user.show', ['username' => $ref->username])).'"'.($context === 'list' ? ' data-prefetch' : '').'>'
            : '<span class="'.implode(' ', $classes).'">';
        $layers = in_array('nm-still', $classes, true) || $plain || $ref->staff() ? '' : self::layers($ref->effect, $name);

        return new HtmlString('<span class="nm-wrap">'.$open.'<bdi>'.$name.'</bdi>'.$layers.($link ? '</a>' : '</span>').self::tags($ref, $plain || ! $link)->toHtml().'</span>');
    }

    private static function layers(?string $effect, string $name): string
    {
        return match ($effect) {
            'shimmer' => '<span class="nm-x" aria-hidden="true"><span class="nm-xm"><span class="nm-xc">'.$name.'</span></span></span>',
            'glitch' => '<span class="nm-x nm-gx" aria-hidden="true">'.str_repeat('<span>'.$name.'</span>', 8).'</span>',
            default => '',
        };
    }

    public static function tags(NameRef $ref, bool $unlinked = false): HtmlString
    {
        $html = '';
        if ($ref->crew !== null) {
            $tag = mb_strtoupper($ref->crew);
            $label = e(Text::get('common.names.crew_label', ['tag' => $tag]));
            $html .= $unlinked
                ? self::SPACE.'<span class="crew-tag" dir="ltr" title="'.$label.'">&lt;'.e($tag).'&gt;</span>'
                : self::SPACE.'<a class="crew-tag" href="'.e(url('/crew/'.$ref->crew)).'" aria-label="'.$label.'" dir="ltr">&lt;'.e($tag).'&gt;</a>';
        }
        if ($ref->rank !== null) {
            $html .= self::SPACE.RankBadge::span($ref->rank)->toHtml();
        }
        if ($ref->staff()) {
            $staff = $ref->role === 'admin' ? 'admin' : 'mod';
            $html .= self::SPACE.'<span class="staff-tag" title="'.e(Text::get('common.staff.title')).'">['.e(Text::get('common.staff.'.$staff)).']</span>';
        }

        return new HtmlString($html);
    }
}
