@extends('layouts.site')

@section('title', __('community.messages.title'))
@section('robots', 'noindex, nofollow')

@section('modules', 'messages')

@section('content')
@include('account.partials.keyring-island')
@include('account.partials.keyring-prompt')
@include('community.messages.partials.list', ['dmRequests' => false])
@endsection
