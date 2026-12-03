@use('App\View\When')
@extends('layouts.site')
@php
    $trendPastes = [];
    $trendNumbers = ['rank' => [], 'viewers' => []];
    foreach ($trending->items as $item) {
        $trendPastes[] = $item->paste;
        $trendNumbers['rank'][$item->paste->id] = $item->rank;
        $trendNumbers['viewers'][$item->paste->id] = $item->uniques;
    }
@endphp

@section('title', __('public.trending.title'))

@section('content')
<h2>{{ __('public.trending.title') }}</h2>
<x-browse-tabs current="trending" />
<p class="meta">{{ __('public.trending.hint') }}</p>
@if ($trending->computedAt === null)
<x-empty :text="__('public.trending.never')" />
@elseif ($trendPastes === [])
<x-empty :text="__('public.trending.empty')" />
@else
<x-paste-list :pastes="$trendPastes" :numbered="true" :numbers="$trendNumbers" :show="['viewers']" :peek="true" />
<p class="hint">{{ __('public.trending.updated', ['when' => When::relative($trending->computedAt)]) }}</p>
@endif
@endsection
