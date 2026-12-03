@use('App\View\Format')
@props(['label', 'hint' => null, 'current' => false, 'count' => null])
<details {{ $attributes->class(['menu']) }}>
<summary aria-haspopup="true" @if ($current === true) class="current" @endif @if (is_int($count) && $count > 0) aria-label="{{ __('common.nav.me_unread', ['count' => Format::number($count)]) }}" @endif>@if (is_int($count))<span class="me-l"><span class="bk" aria-hidden="true">[&nbsp;</span><span class="me-t">{{ $label }}</span><span class="inbox-n me-n" data-inbox-count aria-hidden="true" @if ($count === 0) hidden @endif>{{ $count > 99 ? '99+' : Format::number($count) }}</span>&nbsp;<span class="caret" aria-hidden="true">v</span><span class="bk" aria-hidden="true">&nbsp;]</span></span>@else<span class="bk" aria-hidden="true">[&nbsp;</span>{{ $label }}&nbsp;<span class="caret" aria-hidden="true">v</span><span class="bk" aria-hidden="true">&nbsp;]</span>@endif @if (is_string($hint) && $hint !== '')<span class="sr-only"> {{ $hint }}</span>@endif</summary>
<ul class="menu-list">
{{ $slot }}
</ul>
</details>
