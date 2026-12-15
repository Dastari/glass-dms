import { useQuery } from "@tanstack/react-query";
import { api, type Session } from "./api";

export function useRuleFolders(
  session: Session,
  email: string,
  protocol: string,
) {
  const query = useQuery({
    queryKey: ["rule-folders", session.identity, email, protocol],
    enabled: !!email && !!protocol,
    staleTime: 30000,
    retry: false,
    queryFn: () =>
      api<string[]>("behaviour", {
        action: "rule-folders",
        mailboxEmail: email,
        mailboxProtocol: protocol,
      }),
  });
  return Array.isArray(query.data) ? query.data : [];
}
