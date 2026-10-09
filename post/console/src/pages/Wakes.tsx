import { useEffect, useState } from "react";
import { api, followWakes, type Wake } from "../api";
import { EmptyState, ErrorLine, PageHead } from "../components/ui";
import { when } from "../format";

// Wakes as they are emitted: an address has mail (RFC 0003). The page
// follows the same stream an application can (RFC 0004).
export function Wakes() {
  const [wakes, setWakes] = useState<Wake[]>([]);
  const [error, setError] = useState<string>();
  const [live, setLive] = useState(false);

  useEffect(() => {
    let stop = () => {};
    api.wakes().then(
      (earlier) => {
        setWakes(earlier.slice().reverse());
        setLive(true);
        stop = followWakes(
          (w) => setWakes((list) => (list.some((x) => x.id === w.id) ? list : [w, ...list])),
          (e) => {
            setLive(false);
            setError(e.message);
          },
        );
      },
      (e: Error) => setError(e.message),
    );
    return () => stop();
  }, []);

  return (
    <>
      <PageHead
        title="Wakes"
        lede="Each says an address has mail: many deliveries within the namespace's wake window become one."
      >
        {live ? (
          <span className="live">live</span>
        ) : (
          <span className="mono-muted">not following</span>
        )}
      </PageHead>
      <ErrorLine error={error} />
      {wakes.length === 0 ? (
        <EmptyState
          title="No wakes yet"
          body="When mail is delivered, its address's wake appears here as it is emitted."
        />
      ) : (
        <div className="panel">
          <table>
            <thead>
              <tr>
                <th>Wake</th>
                <th>Address</th>
                <th className="num">Deliveries</th>
                <th>First delivery</th>
                <th>Emitted</th>
              </tr>
            </thead>
            <tbody>
              {wakes.map((w) => (
                <tr key={w.id}>
                  <td className="mono-muted">{w.id}</td>
                  <td>{w.address}</td>
                  <td className="num">{w.deliveries}</td>
                  <td className="time">{when(w.opened_at)}</td>
                  <td className="time">{when(w.emitted_at)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </>
  );
}
