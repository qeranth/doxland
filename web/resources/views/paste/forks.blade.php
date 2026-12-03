@use('App\View\Format')
@extends('layouts.site')

@section('title', __('public.forks.title'))
@section('robots', 'noindex, follow')

@section('content')
<h2>{{ __('public.forks.title') }}</h2>
<p class="share-title"><a href="{{ route('paste.show', ['id' => $paste->id]) }}" @if ($paste->encrypted) data-keep-fragment @endif>@if ($paste->encrypted)<bdi data-e2e-title>{{ __('public.e2e.untitled_wait') }}</bdi>@else<bdi>{{ Format::title($paste) }}</bdi>@endif</a></p>
<p class="hint">{{ __('public.forks.hint') }}</p>
@if ($page->items === [])
<x-empty :text="__('public.forks.empty')" />
@else
<x-paste-list :pastes="$page->items" />
@endif
<x-pager :next="$next" :first="$isFirst ? null : route('paste.forks', ['id' => $paste->id])" />
@endsection
