@use('App\View\Format')
@use('App\View\When')
@extends('layouts.site')

@section('title', __('community.blocked.title'))

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'blocked'])
<h3>{{ __('community.blocked.title') }}</h3>
<p class="hint">{{ __('community.blocked.intro') }}</p>
@if ($items === [])
<x-empty :text="__('community.blocked.empty')" />
@else
<ul class="acct-rows">
@foreach ($items as $entry)
<li class="acct-line"><span><x-name :user="$entry" :name="$entry->username" /> <span class="meta">· {{ Format::rich('community.blocked.since', ['when' => When::html($entry->since)]) }}</span></span>
<form method="post" action="{{ route('user.unblock', ['username' => $entry->username]) }}" class="inline-act">@csrf<button type="submit" class="linkish" aria-label="{{ __('community.blocked.unblock_label', ['name' => $entry->username]) }}">[&nbsp;{{ __('community.blocked.unblock') }}&nbsp;]</button></form></li>
@endforeach
</ul>
@endif
<x-pager :next="$next" />
</div>
@endsection
