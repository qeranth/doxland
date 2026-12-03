@use('App\View\Groups')
@extends('layouts.site')
@php
    $groupView = Groups::from($group ?? null);
@endphp

@section('title', __('community.groups.title'))
@section('robots', 'noindex, nofollow')

@section('modules', 'groups')

@section('content')
@include('account.partials.keyring-island')
@include('account.partials.keyring-prompt')
@if ($groupView === null)
<x-empty :text="__('community.groups.deleted')" />
@else
@include('community.groups.partials.chat', ['chatGroup' => $groupView])
@endif
@endsection
