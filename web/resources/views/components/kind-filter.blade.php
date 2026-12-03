@props(['links'])
@php
    $filterCurrent = 'all';
    foreach ($links as $filterLink) {
        if ($filterLink['current']) {
            $filterCurrent = $filterLink['kind'];
        }
    }
    $filterName = static fn (string $kind): string => $kind === 'all' ? __('public.archive.all') : __('public.kinds.'.$kind);
@endphp
<div class="kind-filter">
<x-menu :label="__('public.archive.kind_filter').' '.$filterName($filterCurrent)" class="menu-start">
@foreach ($links as $filterLink)
<li><a href="{{ $filterLink['url'] }}" @if ($filterLink['current']) aria-current="page" @endif>{{ $filterName($filterLink['kind']) }}</a></li>
@endforeach
</x-menu>
</div>
