@use('App\View\Format')
@use('App\View\When')
@extends('layouts.site')

@section('title', __('account.bookmarks.title'))

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'bookmarks'])
@include('account.partials.pastes-tabs', ['current' => 'bookmarks'])
<p class="hint">{{ __('account.bookmarks.text') }}</p>
@if ($bookmarks === [])
<x-empty :text="__('account.bookmarks.empty')" />
@else
<ol class="acct-plist" aria-label="{{ __('account.bookmarks.title') }}">
@foreach ($bookmarks as $bookmark)
@php
    $marked = $bookmark->paste;
    $title = $marked !== null ? Format::title($marked) : '';
@endphp
<li>
<p class="acct-ptitle">@if ($marked !== null)<a href="{{ route('paste.show', ['id' => $marked->id]) }}">@if ($marked->encrypted){{ __('account.pastes.locked') }}@elseif ($title === '')<span class="meta">{{ __('account.pastes.untitled') }}</span>@else<bdi dir="auto">{{ $title }}</bdi>@endif</a>@else<span class="meta">{{ __('account.bookmarks.unavailable') }}</span> <code class="meta">{{ $bookmark->pasteId }}</code>@endif</p>
<p class="acct-pmeta">@if ($marked !== null)@if ($marked->ownerName !== null)<x-name :user="$marked->ownerRef ?? null" :name="$marked->ownerName" :rank="$marked->ownerRank" />@else{{ __('public.meta.by_anonymous') }}@endif · @endif{{ Format::rich('account.bookmarks.saved', ['when' => When::html($bookmark->createdAt)]) }}
<form method="post" action="{{ route('paste.unbookmark', ['id' => $bookmark->pasteId]) }}" class="inline-act">@csrf<input type="hidden" name="return" value="bookmarks"><button type="submit" class="linkish" aria-label="{{ __('account.bookmarks.remove_label', ['title' => $title === '' ? $bookmark->pasteId : $title]) }}">[&nbsp;{{ __('account.bookmarks.remove') }}&nbsp;]</button></form></p>
</li>
@endforeach
</ol>
@endif
<x-pager :next="$next" :first="$first ? null : route('account.bookmarks')" />
</div>
@endsection
