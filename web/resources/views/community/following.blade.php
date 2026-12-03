@use('App\View\Format')
@extends('layouts.site')

@section('title', __('community.following.title'))
@section('robots', 'noindex, nofollow')

@section('content')
<div class="panel cm-page">
<h2>{{ __('community.following.title') }}</h2>
<x-browse-tabs current="following" />
@if ($followingCount === 0)
<x-empty :text="__('community.following.empty')" :action="['label' => __('community.following.browse'), 'url' => route('browse')]" />
@else
<p class="hint">{{ trans_choice('community.following.intro', $followingCount, ['count' => Format::number($followingCount)]) }}</p>
@if ($pastes === [])
<x-empty :text="__('community.following.nothing')" />
@else
<x-paste-list :pastes="$pastes" :peek="true" :label="__('community.following.title')" />
@endif
<x-pager :next="$next" :first="request()->routeIs('following.after') ? route('following') : null" />
@endif
</div>
@endsection
