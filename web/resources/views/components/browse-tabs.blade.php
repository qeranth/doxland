@props(['current'])
<x-tabs class="browse-tabs" set="browse" :label="__('public.browse.title')" :items="array_values(array_filter([
    ['label' => __('public.browse.newest'), 'url' => url('/browse'), 'current' => $current === 'newest'],
    ['label' => __('public.browse.trending'), 'url' => route('trending'), 'current' => $current === 'trending'],
    ['label' => __('public.browse.best'), 'url' => url('/best'), 'current' => $current === 'best'],
    auth()->check() ? ['label' => __('public.browse.following'), 'url' => url('/following'), 'current' => $current === 'following'] : null,
    ['label' => __('public.browse.archive'), 'url' => route('archive'), 'current' => $current === 'archive', 'aside' => true],
    ['label' => __('public.browse.live'), 'url' => url('/live'), 'current' => $current === 'live', 'aside' => true],
    ['label' => __('public.browse.today'), 'url' => url('/today'), 'current' => $current === 'today', 'aside' => true],
    ['label' => __('public.browse.random'), 'url' => url('/random'), 'current' => false, 'aside' => true],
]))" />
