@extends('layouts.site')
@php
    $firstPage = null;
    foreach ($kindFilter as $filterLink) {
        if ($filterLink['current']) {
            $firstPage = $filterLink['url'];
        }
    }
    $archiveTitle = $kind !== null ? __('public.archive.kind_title', ['kind' => __('public.kinds.'.$kind)]) : __('public.archive.title');
@endphp

@section('title', $archiveTitle)

@push('head')
<link rel="alternate" type="application/atom+xml" title="{{ __('common.feeds.recent.title') }}" href="{{ route('feed.recent') }}">
@endpush

@section('content')
<h2>{{ $archiveTitle }}</h2>
<x-browse-tabs current="archive" />
<x-kind-filter :links="$kindFilter" />
@if ($page->items === [])
<x-empty :text="__('public.archive.empty')" />
@else
<div class="archive-table">
<x-paste-table :pastes="$page->items" :columns="['title', 'author', 'kind', 'comments', 'views', 'created']" :caption="$archiveTitle" />
</div>
<div class="archive-items">
<x-paste-list :pastes="$page->items" />
</div>
@endif
<div class="list-foot">
<x-pager :next="$next" :first="$isFirst ? null : $firstPage" />
<a href="{{ route('feed.recent') }}" title="{{ __('common.lists.feed_title') }}">[&nbsp;{{ __('common.lists.feed') }}&nbsp;]</a>
</div>
@endsection
