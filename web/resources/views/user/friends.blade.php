@use('App\View\NameRef')
@use('App\View\Rows')
@extends('layouts.site')
@php
    $friendsOf = is_string($username ?? null) ? $username : '';
    $friendsRows = [];
    foreach (Rows::items($items ?? []) as $friendsItem) {
        $friendsRef = NameRef::from(data_get($friendsItem, 'user'));
        if ($friendsRef !== null) {
            $friendsRows[] = $friendsRef;
        }
    }
@endphp

@section('title', __('community.friends.of', ['name' => $friendsOf]))
@section('robots', 'noindex, nofollow')

@section('content')
<div class="panel cm-page dm-page" data-friends="user">
<p class="dm-back"><a href="{{ route('user.show', ['username' => $friendsOf]) }}">&lt;-&nbsp;<bdi>{{ $friendsOf }}</bdi></a></p>
<h2>{{ __('community.friends.of', ['name' => $friendsOf]) }}</h2>
@if ($friendsRows === [])
<x-empty :text="__('community.friends.list_empty')" />
@else
<ol class="plist crew-members" aria-label="{{ __('community.friends.list_label', ['name' => $friendsOf]) }}">
@foreach ($friendsRows as $friendsRef)
<li{{ NameRef::rowClass($friendsRef) }}><p class="crew-member"><x-name :user="$friendsRef" context="list" /></p></li>
@endforeach
</ol>
@endif
<div class="list-foot">
<x-pager :next="$next ?? null" />
</div>
</div>
@endsection
