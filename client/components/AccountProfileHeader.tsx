import React, { type ReactElement, type ReactNode } from "react";

import { AccountEmailVerification } from "~/components/AccountEmailVerification";
import { useAccountEmailVerification } from "~/lib/accountEmailVerification";
import CheckIcon from "~/static/images/icons/solid/check.svg";

interface ProfileDetailProps {
  children?: ReactNode;
  label: string;
  trailing?: ReactElement | null;
  value?: string | null;
}

interface Props {
  accountId: string | null;
  email: string | null;
  locale: string | null;
  name: string;
  nickname: string | null;
  provider: string | null;
  updatedAt: string | null;
  username: string | null;
}

// first-and-last initials fallback
const getProfileInitials = (name: string): string => {
  const nameParts = name.trim().split(/\s+/);
  const firstInitial = nameParts[0]?.charAt(0) ?? "";
  const lastInitial =
    nameParts.length > 1 ? (nameParts.at(-1)?.charAt(0) ?? "") : "";

  return `${firstInitial}${lastInitial}`.toUpperCase();
};

// render a profile value with optional inline and supporting details
const ProfileDetail = ({
  children,
  label,
  trailing,
  value,
}: ProfileDetailProps): ReactElement | null => {
  // omit profile fields without a value
  if (!value) {
    return null;
  }
  return (
    <div className="min-w-0 bg-black/10 px-5 py-4 sm:px-6">
      <dt className="text-2xs font-bold uppercase tracking-wider text-white/80">
        {label}
      </dt>
      <dd
        aria-live={children || trailing ? "polite" : undefined}
        className="mt-1 min-w-0 break-words font-medium text-white"
      >
        {trailing ? (
          <span className="inline-flex max-w-full items-center gap-2">
            <span className="min-w-0 break-all">{value}</span>
            {trailing}
          </span>
        ) : (
          value
        )}
        {children}
      </dd>
    </div>
  );
};

// show account identity with verification beside or beneath the account id
export const AccountProfileHeader = ({
  accountId,
  email,
  locale,
  name,
  nickname,
  provider,
  updatedAt,
  username,
}: Props): ReactElement => {
  const { profile } = useAccountEmailVerification();
  // verified accounts show only the check beside their account id
  const verified = profile?.verified === true && Boolean(profile.email);
  return (
    <section
      aria-labelledby="account-profile-name"
      className="overflow-hidden rounded-2xl border border-green-dark/20 bg-gradient-to-br from-green-dark via-green-dark to-blue-dark shadow-lg dark:border-white/10"
    >
      <header className="p-5 sm:p-6">
        <div className="flex min-w-0 items-start gap-4 sm:items-center">
          <div
            aria-hidden="true"
            className="flex h-14 w-14 shrink-0 items-center justify-center rounded-full border border-white/30 bg-white/15 text-2xl font-black text-white shadow-inner sm:h-16 sm:w-16"
          >
            {getProfileInitials(name)}
          </div>
          <div className="min-w-0">
            <p className="text-xs font-bold uppercase tracking-wider text-white/80">
              Profile
            </p>
            <h2
              className="mt-1 break-words text-2xl font-black leading-tight text-white sm:text-3xl"
              id="account-profile-name"
            >
              {name}
            </h2>
            {email && (
              <p className="mt-1 break-all text-sm font-medium text-white/80">
                {email}
              </p>
            )}
          </div>
        </div>
      </header>
      <dl className="grid gap-px bg-white/15 sm:grid-cols-2 lg:grid-cols-3">
        <ProfileDetail
          label="Account ID"
          trailing={
            verified ? (
              <CheckIcon
                aria-label="Email verified"
                className="h-4 w-4 shrink-0 text-green-300"
                role="img"
              />
            ) : null
          }
          value={accountId}
        >
          {!verified && <AccountEmailVerification />}
        </ProfileDetail>
        <ProfileDetail label="Nickname" value={nickname} />
        <ProfileDetail label="Username" value={username} />
        <ProfileDetail label="Language" value={locale} />
        <ProfileDetail label="Logged in with" value={provider} />
        <ProfileDetail label="Updated" value={updatedAt} />
      </dl>
    </section>
  );
};
