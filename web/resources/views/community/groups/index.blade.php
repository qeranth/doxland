@use('App\View\Groups')
@extends('layouts.site')
@php
    $groupsList = Groups::list($groups ?? []);
@endphp

@section('title', __('community.groups.title'))
@section('robots', 'noindex, nofollow')

@section('modules', 'groups')

@section('content')
@include('account.partials.keyring-island')
@include('account.partials.keyring-prompt')
<div class="panel cm-page dm-page" data-groups="list" data-me="{{ is_string($me ?? null) ? $me : '' }}" data-api="{{ url('/j/dm') }}">
<h2>{{ __('community.groups.title') }}</h2>
@include('community.groups.partials.tabs', ['groupsTab' => 'groups', 'groupsInvites' => $invites ?? null])
<noscript><p class="hint">{{ __('community.messages.nojs') }}</p></noscript>
@if ($groupsList === [])
<x-empty :text="__('community.groups.empty')" />
@else
<ol class="plist dm-list" aria-label="{{ __('community.groups.label') }}">
@foreach ($groupsList as $groupsRow)
@include('community.groups.partials.row', ['rowGroup' => $groupsRow])
@endforeach
</ol>
@endif
@if (($next ?? null) !== null)
<div class="list-foot">
<x-pager :next="$next" />
</div>
@endif
<p class="actions"><a class="btn primary" href="{{ url('/groups/new') }}">[&nbsp;{{ __('community.groups.new') }}&nbsp;]</a></p>
</div>
@endsection
