@use('App\View\Format')
@use('App\View\NameRef')
@use('App\View\When')
@extends('layouts.site')

@php
    $title = $list === 'following' ? __('community.followers.following_title') : __('community.followers.title');
    $me = auth()->user();
@endphp

@section('title', $title)
@section('robots', 'noindex, nofollow')

@section('content')
<div class="panel cm-page">
<h2>{{ $title }}</h2>
<p class="hint">{{ __('community.followers.private') }}</p>
@if ($items === [])
<x-empty :text="$list === 'following' ? __('community.followers.following_empty') : __('community.followers.empty')" />
@else
<ul class="acct-rows" aria-label="{{ $title }}">
@foreach ($items as $person)
@php($personRef = NameRef::from($person, $person->username, $person->rank))
<li @class(['acct-line', ...($personRef?->rowClasses() ?? [])])><span><x-name :user="$personRef" context="list" /> <span class="meta">· {{ Format::rich('community.followers.since', ['when' => When::html($person->since)]) }}</span></span></li>
@endforeach
</ul>
@endif
<x-pager :next="$next" />
@if ($me !== null)
<p class="actions"><a href="{{ route('user.show', ['username' => $me->username]) }}">[&nbsp;{{ __('community.followers.back') }}&nbsp;]</a></p>
@endif
</div>
@endsection
