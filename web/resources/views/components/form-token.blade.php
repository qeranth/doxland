@props(['token' => null])
@if (is_string($token) && preg_match('/\A[A-Za-z0-9_-]{43}\z/', $token) === 1)
<input type="hidden" name="form_token" value="{{ $token }}">
@endif
