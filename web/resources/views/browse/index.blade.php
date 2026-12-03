@extends('layouts.site')

@section('title', __('public.browse.title'))

@push('head')
<link rel="alternate" type="application/atom+xml" title="{{ __('common.feeds.recent.title') }}" href="{{ route('feed.recent') }}">
@endpush

@section('content')
<h2>{{ __('public.browse.title') }}</h2>
<x-browse-tabs current="newest" />
@if ($pastes === [])
<x-empty :text="__('public.browse.empty')" />
@else
<x-paste-list :pastes="$pastes" :peek="true" />
@endif
<div class="list-foot">
<x-pager :next="$next" :first="request()->routeIs('browse.after') ? url('/browse') : null" />
<a href="{{ route('feed.recent') }}" title="{{ __('common.lists.feed_title') }}">[&nbsp;{{ __('common.lists.feed') }}&nbsp;]</a>
</div>
@endsection
