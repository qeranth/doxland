@props(['items', 'label', 'set' => null])
@php
    $tabsMain = array_values(array_filter($items, static fn (array $item): bool => ($item['aside'] ?? false) !== true));
    $tabsAside = array_values(array_filter($items, static fn (array $item): bool => ($item['aside'] ?? false) === true));
    $tabsSet = is_string($set) && preg_match('/\A[a-z_]{1,24}\z/', $set) === 1 ? $set : null;
@endphp
@if ($tabsSet !== null)
@push('tabs')
{{ $tabsSet }}
@endpush
@endif
<nav {{ $attributes->class(['tabs', 'tabs-n'.count($tabsMain)]) }} aria-label="{{ $label }}" @if ($tabsSet !== null) data-tabs="{{ $tabsSet }}" @endif>
<ul>
@foreach ($tabsMain as $item)
<li><a href="{{ $item['url'] }}" @if (($item['current'] ?? false) === true) aria-current="page" @endif><span class="bk" aria-hidden="true">[&nbsp;</span>{{ $item['label'] }}<span class="bk" aria-hidden="true">&nbsp;]</span></a></li>
@endforeach
@if ($tabsAside !== [])
<li class="tab-aside">@foreach ($tabsAside as $item)<a href="{{ $item['url'] }}" @if (($item['current'] ?? false) === true) aria-current="page" @endif>{{ $item['label'] }}</a>@endforeach</li>
@endif
</ul>
</nav>
