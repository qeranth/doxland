@use('App\View\Format')
@extends('layouts.site')
@php
    $limited = ! $paste->burnAfterRead && $paste->maxViews !== null;
    $left = max(0, (int) $paste->viewsLeft);
    $author = $paste->ownerId !== null && auth()->id() === $paste->ownerId;
@endphp

@section('title', $limited ? __('public.limit.title') : __('public.burn.title'))
@section('robots', 'noindex, nofollow')

@section('modules', 'paste-view')

@section('content')
<div class="gate">
<h2>{{ $limited ? __('public.limit.title') : __('public.burn.title') }}</h2>
@include('paste.partials.meta')
<p class="lead">{{ $limited ? trans_choice('public.burn.views_text', $left, ['count' => Format::number($left)]) : __('public.burn.text') }}</p>
@if ($author)
<p class="meta">{{ __('public.limit.author') }}</p>
@endif
<form method="post" action="{{ route('paste.burn', ['id' => $paste->id]) }}" class="form" data-keep-fragment>
@csrf
<input type="hidden" name="view" value="{{ in_array($requestedView ?? '', ['text', 'code'], true) ? $requestedView : '' }}">
<div class="submit"><x-button :primary="true">{{ __('public.burn.submit') }}</x-button> <a href="{{ route('home') }}">[&nbsp;{{ __('public.burn.cancel') }}&nbsp;]</a></div>
</form>
</div>
@endsection
