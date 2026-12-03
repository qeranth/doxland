@extends('layouts.site')
@php
    $firstPage = null;
    foreach ($kindFilter as $filterLink) {
        if ($filterLink['current']) {
            $firstPage = $filterLink['url'];
        }
    }
@endphp

@section('title', __('public.search.results_title', ['query' => $query]))
@section('robots', 'noindex, follow')

@section('content')
<h2>{{ __('public.search.title') }}</h2>
@include('search.box')
<p class="hint">{{ __('public.search.hint') }}</p>
@if ($page->items === [])
<x-empty :text="__('public.search.empty', ['query' => $query])" :action="['label' => __('public.browse.title'), 'url' => url('/browse')]" />
@else
@if ($mode === 'fuzzy')
<p class="meta">{{ __('public.search.fuzzy') }}</p>
@endif
<x-paste-list :pastes="$page->items" :snippets="$snippets" :peek="true" :label="__('public.search.results')" />
@endif
<x-pager :next="$next" :first="$isFirst ? null : $firstPage" />
@endsection
