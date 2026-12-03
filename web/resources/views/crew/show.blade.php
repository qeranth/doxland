@use('App\Core\Data\PasteMeta')
@use('App\View\Crews')
@use('App\View\Format')
@use('App\View\NameRef')
@use('App\View\Rows')
@extends('layouts.site')
@php
    $crewView = Crews::from($crew ?? null);
    $crewPastes = [];
    foreach (Rows::items($pastes ?? []) as $crewItem) {
        $crewItemPaste = data_get($crewItem, 'paste');
        if ($crewItemPaste instanceof PasteMeta) {
            $crewPastes[] = ['paste' => $crewItemPaste, 'members' => data_get($crewItem, 'mode') === 'members', 'entry' => data_get($crewItem, 'entry'), 'epoch' => data_get($crewItem, 'epoch'), 'root' => data_get($crewItem, 'root')];
        }
    }
@endphp

@section('title', $crewView?->label() ?? __('public.crew.gone'))
@section('robots', 'noindex, nofollow')

@section('modules', 'crew')

@section('content')
@include('account.partials.keyring-island')
@include('account.partials.keyring-prompt')
@if ($crewView === null)
<x-empty :text="__('public.crew.gone')" />
@else
@include('crew.partials.head', ['crewTab' => 'pastes'])
@if ($crewPastes === [])
<x-empty :text="__('public.crew.empty_pastes')" />
@else
<ol class="plist crew-pastes" aria-label="{{ __('public.crew.tabs.pastes') }}">
@foreach ($crewPastes as $crewPasteItem)
@php
    $crewPaste = $crewPasteItem['paste'];
    $crewMembers = $crewPasteItem['members'];
    $crewOwner = NameRef::from($crewPaste->ownerRef ?? null, $crewPaste->ownerName, $crewPaste->ownerRank);
    $crewTitle = Format::title($crewPaste);
@endphp
<li @if ($crewMembers) data-crew-paste="{{ $crewPaste->id }}" @if (is_string($crewPasteItem['entry']) && is_string($crewPasteItem['root']) && is_int($crewPasteItem['epoch'])) data-root="{{ $crewPasteItem['root'] }}" data-entry="{{ $crewPasteItem['entry'] }}" data-epoch="{{ $crewPasteItem['epoch'] }}" @endif @endif>
<a @class(['t', 'untitled' => $crewMembers || $crewTitle === '']) href="{{ route('paste.show', ['id' => $crewPaste->id]) }}" dir="auto">@if ($crewMembers)<span data-crew-title>{{ __('account.pastes.encrypted_title') }}</span>@else<bdi>{{ $crewTitle === '' ? __('public.untitled') : $crewTitle }}</bdi>@endif</a>
<p class="m"><bdi>@if ($crewOwner !== null)<x-name :user="$crewOwner" context="list" />@else{{ __('public.meta.by_anonymous') }}@endif</bdi> <bdi><x-when :at="$crewPaste->createdAt" /></bdi>@if (! $crewMembers) <bdi>{{ trans_choice('public.meta.lines', $crewPaste->lineCount, ['count' => Format::number($crewPaste->lineCount)]) }}</bdi>@else <bdi class="tag">{{ __('public.crew.members_only') }}</bdi>@endif</p>
</li>
@endforeach
</ol>
@endif
@php($crewFirst = request()->routeIs('crew.show.after') ? $crewView->url() : null)
@if (($next ?? null) !== null || $crewFirst !== null)
<div class="list-foot">
<x-pager :next="$next ?? null" :first="$crewFirst" />
</div>
@endif
<p class="hint">{{ __('public.crew.members_served') }}</p>
@endif
@endsection
