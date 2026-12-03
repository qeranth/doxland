@use('App\View\Crews')
@use('App\View\Groups')
@extends('layouts.site')
@php
    $crewView = Crews::from($crew ?? null);
    $crewChat = Groups::from($group ?? null);
@endphp

@section('title', $crewView?->label() ?? __('public.crew.gone'))
@section('robots', 'noindex, nofollow')

@section('modules', 'crew,groups')

@section('content')
@include('account.partials.keyring-island')
@include('account.partials.keyring-prompt')
@if ($crewView === null || $crewChat === null || $crewChat->family !== 'crew')
<x-empty :text="__('public.crew.gone')" />
@else
@include('crew.partials.head', ['crewTab' => 'chat'])
@include('community.groups.partials.chat', ['chatGroup' => $crewChat])
@endif
@endsection
