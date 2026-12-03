@props(['label', 'items', 'current' => null, 'more' => [], 'moreLabel' => null, 'narrow' => [], 'set' => null, 'staff' => false])
@use('App\View\Format')
@use('Illuminate\Support\HtmlString')
@php
    $inMenu = array_key_exists((string) $current, $more);
    $narrowCurrent = in_array($current, $narrow, true);
    $moreText = $moreLabel ?? __('account.nav.more');
    $namesCurrent = $staff === true;
    $open = new HtmlString($namesCurrent ? '[&nbsp;' : '<span class="bk" aria-hidden="true">[&nbsp;</span>');
    $shut = new HtmlString($namesCurrent ? '&nbsp;]' : '<span class="bk" aria-hidden="true">&nbsp;]</span>');
    $summaryParts = match (true) {
        $inMenu && $namesCurrent => [['text' => $more[$current]['label'], 'class' => null]],
        $inMenu => [['text' => $more[$current]['label'], 'class' => 'panel-wide-text'], ['text' => $moreText, 'class' => 'panel-narrow-text']],
        $narrowCurrent && $namesCurrent => [['text' => $items[$current]['label'], 'class' => 'panel-narrow-text'], ['text' => $moreText, 'class' => 'panel-wide-text']],
        default => [['text' => $moreText, 'class' => null]],
    };
    $plain = array_filter($more, static fn (array $item): bool => ! ($item['danger'] ?? false));
    $danger = array_filter($more, static fn (array $item): bool => $item['danger'] ?? false);
    $count = static fn (array $item): ?int => is_int($item['count'] ?? null) && $item['count'] > 0 ? $item['count'] : null;
    $tabsSet = is_string($set) && preg_match('/\A[a-z_]{1,24}\z/', $set) === 1 ? $set : null;
    $hasMore = $more !== [] || $narrow !== [];
    $phoneBoxes = count(array_diff(array_keys($items), $narrow)) + ($hasMore ? 1 : 0);
@endphp
@if ($tabsSet !== null)
@push('tabs')
{{ $tabsSet }}
@endpush
@endif
<nav {{ $attributes->class(['panel-tabs', 'panel-more-row' => $hasMore && $phoneBoxes % 2 === 1]) }} aria-label="{{ $label }}">
<div class="tabs" @if ($tabsSet !== null) data-tabs="{{ $tabsSet }}" @endif>
<ul>
@foreach ($items as $key => $item)
<li @if (in_array($key, $narrow, true)) class="panel-wide" @endif><a href="{{ $item['url'] }}" @if ($current === $key) aria-current="page" @endif>{{ $open }}{{ $item['label'] }}@if ($count($item) !== null) {{ $count($item) > 99 ? '99+' : Format::number($count($item)) }}@endif{{ $shut }}</a></li>
@endforeach
@if ($hasMore)
<li class="panel-more-item"><details class="menu panel-more"><summary aria-haspopup="true" @class(['current' => $inMenu, 'panel-current-narrow' => $narrowCurrent])>@foreach ($summaryParts as $part)<span @if ($part['class'] !== null) class="{{ $part['class'] }}" @endif>{{ $open }}{{ $part['text'] }}&nbsp;<span class="caret" aria-hidden="true">v</span>{{ $shut }}</span>@endforeach</summary>
<ul class="menu-list">
@foreach ($narrow as $key)
<li class="panel-narrow-item"><a href="{{ $items[$key]['url'] }}" @if ($current === $key) aria-current="page" @endif>{{ $items[$key]['label'] }}@if ($count($items[$key]) !== null) <span class="count">({{ Format::number($count($items[$key])) }})</span>@endif</a></li>
@endforeach
@foreach ($plain as $key => $item)
<li><a href="{{ $item['url'] }}" @if ($current === $key) aria-current="page" @endif>{{ $item['label'] }}@if ($count($item) !== null) <span class="count">({{ Format::number($count($item)) }})</span>@endif</a></li>
@endforeach
@if ($danger !== [])
<li class="sep" role="separator"></li>
@foreach ($danger as $key => $item)
<li><a class="danger" href="{{ $item['url'] }}" @if ($current === $key) aria-current="page" @endif>{{ $item['label'] }}</a></li>
@endforeach
@endif
</ul>
</details></li>
@endif
</ul>
</div>
</nav>
