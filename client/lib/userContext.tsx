import { createContext, useContext } from "react";
import type {
  AppMetadata,
  CurrentUser,
  UserUpdatePayload,
} from "shared/contracts/user";

/** exposes only declared client state fields */
export interface UserState extends AppMetadata {
  favoriteRouteIds: string[];
  isAuthenticated: boolean;
  isUserLoading: boolean;
  user: CurrentUser | null;
  userError: Error | null;
}

/** controls token lookup and account synchronization */
export interface AccessTokenOptions {
  bypassCache?: boolean;
  forceInteractive?: boolean;
  skipUserRefresh?: boolean;
}

export interface UserActions {
  deleteAccount: (
    confirmation: string,
    continuingBillingAcknowledged?: boolean
  ) => Promise<void>;
  getAccessToken: (options?: AccessTokenOptions) => Promise<string | undefined>;
  refreshUser: (inputToken?: string) => Promise<void>;
  updateUser: (data: UserUpdatePayload) => Promise<void>;
}

export type UserResponse = [UserState, UserActions];

export const anonymousUser: UserResponse = [
  {
    favoriteRouteIds: [],
    isAuthenticated: false,
    isUserLoading: false,
    user: null,
    userError: null,
  },
  {
    deleteAccount: async () => await Promise.resolve(),
    getAccessToken: async () => await Promise.resolve(undefined),
    refreshUser: async () => await Promise.resolve(),
    updateUser: async () => await Promise.resolve(),
  },
];

export const UserContext = createContext<UserResponse>(anonymousUser);

/** Browser-neutral reader for anonymous document trees and live providers. */
export const useUser = (): UserResponse => useContext(UserContext);
